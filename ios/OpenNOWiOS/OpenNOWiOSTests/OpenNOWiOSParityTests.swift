import XCTest
import UIKit
import WebRTC
import CoreVideo
import CoreMedia
import SwiftUI
import Metal

#if canImport(MetalFX)
import MetalFX
#endif
import CoreImage
@testable import OpenNOWiOS

typealias QueueActivityAttributes = OpenNOWiOS.QueueActivityAttributes
typealias QueueActivityPresentation = OpenNOWiOS.QueueActivityPresentation
typealias QueueActivityProgress = OpenNOWiOS.QueueActivityProgress

@MainActor
private final class GameDetailsPresentationTestDriver: ObservableObject {
    @Published var selectedGame: CloudGame?
    var activate: (() -> Void)?
    var registry: GameDetailsTransitionRegistry?
}

private struct GameDetailsPresentationTestSource: View {
    @Environment(\.gameDetailsTransition) private var transition
    @ObservedObject var driver: GameDetailsPresentationTestDriver
    let game: CloudGame
    let sourceID: UUID

    var body: some View {
        Color.blue.frame(width: 160, height: 240)
            .gameDetailsArtworkSource(id: sourceID)
            .onAppear {
                driver.registry = transition?.registry
                driver.activate = {
                    transition?.selectSource(GameDetailsTransitionOrigin(sourceID: sourceID, gameKey: catalogStableGameKey(game)))
                    driver.selectedGame = game
                }
            }
    }
}

private struct GameDetailsPresentationTestRoot: View {
    @ObservedObject var driver: GameDetailsPresentationTestDriver
    let store: OpenNOWStore
    let game: CloudGame
    let sourceID: UUID

    var body: some View {
        GameDetailsPresentationTestSource(driver: driver, game: game, sourceID: sourceID)
            .presentGameDetailsSheet(selectedGame: $driver.selectedGame, store: store) { _, _ in }
    }
}

final class OpenNOWiOSParityTests: XCTestCase {
    func testAbandonedArtworkLoadReleasesItsDownload() async throws {
        let started = expectation(description: "Artwork download started")
        let canceled = expectation(description: "Unobserved artwork download canceled")
        let pipeline = OpenNOWRemoteImagePipeline { _ in
            started.fulfill()
            do {
                try await Task.sleep(nanoseconds: 30_000_000_000)
                return UIImage()
            } catch {
                canceled.fulfill()
                throw error
            }
        }
        let request = OpenNOWImageLoadRequest(url: URL(string: "https://artwork.invalid/\(UUID())")!, targetPixelSize: 200)
        let subscriber = Task { try await pipeline.load(request) }
        await fulfillment(of: [started], timeout: 2)
        subscriber.cancel()
        await fulfillment(of: [canceled], timeout: 2)
        do {
            _ = try await subscriber.value
            XCTFail("Canceled artwork must not reach a reused card")
        } catch {
            XCTAssertTrue(error is CancellationError)
        }
    }

    func testSettingsSearchFindsSupportedPages() {
        XCTAssertTrue(SettingsPage.streamQuality.matches(" RÉSOLÚTION \n FPS "))
        XCTAssertTrue(SettingsPage.video.matches("MetalFX HDR"))
        XCTAssertTrue(SettingsPage.connection.matches("server selector"))
        XCTAssertTrue(SettingsPage.keyboard.matches("clear confirmation"))
        XCTAssertTrue(SettingsPage.touchController.matches("dead zone"))
        XCTAssertTrue(SettingsPage.diagnostics.matches("upload logs"))
        XCTAssertFalse(SettingsPage.catalog.matches("microphone"))
        XCTAssertTrue(SettingsPage.consoleMode.matches("console"))
        XCTAssertFalse(SettingsPage.allCases.contains { $0.matches("gyroscope") })
    }

    /// §6.5: the account card, then these categories in this order, with their summaries verbatim.
    func testSettingsLandingOrder() {
        XCTAssertEqual(SettingsCategory.landing.map(\.title),
                       ["Stream", "Input", "Interface", "General", "Advanced", "About"])
        XCTAssertEqual(SettingsCategory.landing.map(\.summary), [
            "Resolution, codec, HDR, region",
            "Mouse, keyboard, touch, controller",
            "Appearance, catalog, stats, and sessions",
            "Privacy, welcome tour, and app data",
            "Experimental features and diagnostics",
            "Version, links, and thanks",
        ])
        XCTAssertEqual(SettingsCategory.landing.map(\.symbolName),
                       ["play.rectangle", "keyboard", "paintpalette", "gearshape", "flask", "info.circle"])
        XCTAssertFalse(SettingsCategory.landing.contains(.account), "Account is the card, not a second row")
    }

    /// §6.5: Stream › Quality offers only values the app can request.
    func testQualityControlsUseResolverValues() {
        XCTAssertEqual(SettingsStreamQualityOptions.frameRates(membershipTier: "ULTIMATE"), [30, 60, 90, 120])
        XCTAssertEqual(SettingsStreamQualityOptions.frameRates(membershipTier: "PERFORMANCE"), [30, 60])
        XCTAssertEqual(SettingsStreamQualityOptions.frameRates(membershipTier: "FREE"), [30, 60])
        XCTAssertEqual(SettingsStreamQualityOptions.frameRates(membershipTier: nil), [30, 60])
        XCTAssertEqual(SettingsStreamQualityOptions.bitrates, [0, 5, 10, 15, 20, 25, 30, 35, 40, 50, 60, 75, 100])
        XCTAssertEqual(SettingsStreamQualityOptions.bitrateLabel(0), "Auto")
        XCTAssertEqual(SettingsStreamQualityOptions.bitrateLabel(75), "75 Mbps")
        XCTAssertEqual(SettingsStreamQualityOptions.aspectRatios,
                       ["16:9", "16:10", "4:3", "5:4", "20:9", "21:9", "24:10", "32:9"])
        XCTAssertEqual(SettingsStreamQualityOptions.qualities, ["Balanced", "Data Saver", "Quality"])
    }

    /// §1.6: a migrated custom wallpaper is drawn by the screen background at 30 %.
    func testCustomBackgroundRendersAtThirtyPercent() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data(
            #"{"catalogWallpaperEnabled":true,"catalogWallpaperFilename":"a.jpg"}"#.utf8))
        let background = OpenNOWScreenBackground(settings: legacy)
        XCTAssertEqual(background.style, .custom)
        XCTAssertEqual(background.customFilename, "a.jpg")
        XCTAssertEqual(background.imageOpacity, 0.30, accuracy: 0.0001)
        XCTAssertEqual(OpenNOWScreenBackground(settings: .default).imageOpacity, 0.30, accuracy: 0.0001)
    }

    func testDefaultTouchLayoutResetPreservesOtherPreferencesAndProfiles() {
        var settings = AppSettings.default
        var layout = TouchControlLayout.standard
        layout.scale = 1.4
        layout.opacity = 0.3
        layout.independentPositions = ["a": TouchControlPoint(x: 0.2, y: 0.4)]
        settings.touchControlLayouts["default"] = layout
        settings.touchControlLayouts["custom"] = layout
        settings.touch.nativeTouchScrollScale = 1.7
        settings.touch.joystickDeadZone = 0.2
        settings.touch.edgePadding = 29
        settings.touch.bottomPadding = 31
        settings.touch.leftOffsetX = 10
        settings.touch.rightOffsetY = -12
        settings.mouseSensitivity = 2
        var expected = settings
        expected.touch.resetLayout()
        expected.touchControlLayouts["default"] = .standard
        settings.resetDefaultTouchLayout()
        XCTAssertEqual(settings, expected)
    }

    func testEndAllConfirmationRejectsReplacedAndAdvancedSessions() {
        var session = queueFixture()
        let target = SessionTerminationConfirmation(generation: UUID(), operation: UUID(),
            activeID: session.id, activeStatus: session.status, remoteStatuses: [:])
        XCTAssertTrue(target.matches(active: session, remote: []))
        XCTAssertFalse(target.matches(active: nil, remote: []))
        session.status = 3
        XCTAssertFalse(target.matches(active: session, remote: []))
        let replacement = SessionTerminationConfirmation(generation: UUID(), operation: UUID(),
            activeID: "replacement", activeStatus: session.status, remoteStatuses: [:])
        XCTAssertFalse(replacement.matches(active: session, remote: []))
    }

    func testRecentlyPlayedUsesAbsoluteDatesAndKeepsNeverPlayedLast() {
        func game(_ title: String, _ date: String?) -> CloudGame {
            var option = GameLaunchOption(storefront: "STEAM", appId: title, supportedControls: nil)
            option.lastPlayedDate = date
            return Self.makeGame(title: title, controls: [], options: [option])
        }
        let oldest = game("Oldest", "2026-10-01T15:30:00+02:00")
        let latest = game("Latest", "2026-10-01T14:00:00.500Z")
        let never = game("Never", nil)
        let invalid = game("Invalid", "not-a-date")
        XCTAssertEqual(CatalogSortMode.lastPlayed.sorted([never, oldest, latest, invalid]), [latest, oldest, invalid, never])
    }

    func testLibraryIndexFiltersAndSortsLatestVariantByAbsoluteDate() throws {
        func game(_ title: String, _ dates: [String]) -> CloudGame {
            let options = dates.enumerated().map { index, date in
                GameLaunchOption(storefront: "STEAM", appId: "\(title)-\(index)", supportedControls: ["KEYBOARD_MOUSE"],
                    libraryStatus: "PLATFORM_SYNC", lastPlayedDate: date)
            }
            return Self.makeGame(title: title, controls: [], options: options)
        }
        let alpha = game("Alpha", ["2026-10-01T15:30:00+02:00", "2026-10-01T14:00:00.500Z"])
        let beta = game("Beta", ["2026-10-01T14:00:00Z"])
        let never = game("Never", ["invalid"])
        let index = try LibraryCatalogIndex(games: [never, beta, alpha])
        var criteria = LibraryScreenCriteria()
        XCTAssertEqual(try index.items(matching: criteria, favoriteIDs: []).map(\.game), [alpha, beta, never])
        criteria.favoritesOnly = true
        XCTAssertEqual(try index.items(matching: criteria, favoriteIDs: [beta.id]).map(\.game), [beta])
        criteria.clearNarrowing()
        criteria.query = " ALPHA \n Steam "
        XCTAssertEqual(try index.items(matching: criteria, favoriteIDs: []).map(\.game), [alpha])
        criteria.storefront = "EPIC"
        XCTAssertTrue(try index.items(matching: criteria, favoriteIDs: []).isEmpty)
        criteria.clearNarrowing()
        criteria.touchOnly = true
        XCTAssertTrue(try index.items(matching: criteria, favoriteIDs: []).isEmpty)
    }

    func testLibraryProjectionPerformanceForLargeLibrary() throws {
        let games = (0..<2500).map { Self.makeGame(title: "Game \($0)", controls: []) }
        let index = try LibraryCatalogIndex(games: games)
        var criteria = LibraryScreenCriteria()
        criteria.query = "Game 24"
        measure {
            do {
                let items = try index.items(matching: criteria, favoriteIDs: [])
                XCTAssertFalse(items.isEmpty)
            } catch {
                XCTFail("Projection failed: \(error)")
            }
        }
    }

    func testReconnectKeepsAllocatedLauncherAndDecodesLegacySession() throws {
        XCTAssertEqual(SessionLifecyclePolicy.allocatedAppID(in: [
            "sessionRequestData": ["appId": "epic-variant"]
        ], fallback: "steam-default"), "epic-variant")
        XCTAssertEqual(SessionLifecyclePolicy.allocatedAppID(in: [
            "sessionRequestData": ["appId": 12345]
        ]), "12345")
        XCTAssertEqual(SessionLifecyclePolicy.allocatedAppID(in: [:], fallback: "epic-variant"), "epic-variant")
        XCTAssertNil(SessionLifecyclePolicy.allocatedAppID(in: [:]))
        XCTAssertNil(SessionLifecyclePolicy.allocatedAppID(in: ["sessionRequestData": ["appId": true]]))
        var session = queueFixture()
        session.allocatedAppId = "epic-variant"
        let data = try JSONEncoder().encode(session)
        XCTAssertEqual(try JSONDecoder().decode(ActiveSession.self, from: data).allocatedAppId, "epic-variant")
        var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        legacy.removeValue(forKey: "allocatedAppId")
        let oldData = try JSONSerialization.data(withJSONObject: legacy)
        XCTAssertNil(try JSONDecoder().decode(ActiveSession.self, from: oldData).allocatedAppId)
    }

    @MainActor
    func testResizableScenesSupportAllOrientations() throws {
        let orientations = try XCTUnwrap(Bundle.main.object(forInfoDictionaryKey: "UISupportedInterfaceOrientations") as? [String])
        XCTAssertEqual(Set(orientations), Set([
            "UIInterfaceOrientationPortrait", "UIInterfaceOrientationPortraitUpsideDown",
            "UIInterfaceOrientationLandscapeLeft", "UIInterfaceOrientationLandscapeRight"
        ]))
        if #available(iOS 27.0, *) {
            XCTAssertEqual(StreamOrientation.supportedOrientations, .all)
            let host = NativeStreamHostingController(rootView: AnyView(Color.black))
            XCTAssertEqual(host.supportedInterfaceOrientations, .landscape)
            host.releaseSystemPreferences(restoreOrientation: false)
            XCTAssertEqual(host.supportedInterfaceOrientations, .all)
        }
    }

    @MainActor
    func testQueueActionsUseCompactVisualsAndAccessibleTouchTargets() {
        for title in ["Minimize", "Cancel"] {
            let host = UIHostingController(rootView: Button(title, action: {})
                .buttonStyle(QueueActionButtonStyle()))
            let size = host.sizeThatFits(in: CGSize(width: 430, height: 200))
            XCTAssertGreaterThanOrEqual(size.width, 44)
            XCTAssertGreaterThanOrEqual(size.height, 44)
            XCTAssertLessThan(size.width, 160)
            XCTAssertLessThan(size.height, 60)
            let accessibleHost = UIHostingController(rootView: Button(title, action: {})
                .buttonStyle(QueueActionButtonStyle())
                .environment(\.dynamicTypeSize, .accessibility3))
            let accessibleSize = accessibleHost.sizeThatFits(in: CGSize(width: 430, height: 200))
            XCTAssertGreaterThan(accessibleSize.height, size.height)
        }
    }

    @MainActor
    func testContinuePlayingDismissalPreservesLiveSessionAndCanBeRestored() {
        let defaults = UserDefaults.standard
        let keys = ["OpenNOW.iOS.settings", "OpenNOW.iOS.activeSession", "OpenNOW.iOS.activeStreamSettings"]
        let saved = keys.map { defaults.data(forKey: $0) }
        defer {
            for (key, value) in zip(keys, saved) {
                if let value { defaults.set(value, forKey: key) }
                else { defaults.removeObject(forKey: key) }
            }
        }
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 1, isSettingUp: true)
        store.streamSession = store.activeSession
        let active = store.activeSession
        let stream = store.streamSession
        let resumableIDs = store.resumableSessions.map(\.id)
        var option = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil)
        option.lastPlayedDate = "2026-10-01T12:00:00Z"
        let game = Self.makeGame(title: "Recent", controls: [], options: [option])
        store.dismissContinuePlaying(game)
        XCTAssertTrue(store.settings.isContinuePlayingDismissed(game))
        XCTAssertEqual(store.activeSession, active)
        XCTAssertEqual(store.streamSession, stream)
        XCTAssertEqual(store.resumableSessions.map(\.id), resumableIDs)
        store.restoreContinuePlaying()
        XCTAssertFalse(store.settings.isContinuePlayingDismissed(game))
        XCTAssertEqual(store.activeSession, active)
        XCTAssertEqual(store.streamSession, stream)
    }

    @MainActor
    func testContinuePlayingDismissalCannotRevealAnOlderCatalogDuplicate() {
        var option = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil)
        option.lastPlayedDate = "2026-10-01T12:00:00Z"
        let older = Self.makeGame(title: "Recent", controls: [], options: [option])
        option.lastPlayedDate = "2026-10-02T12:00:00Z"
        let newer = Self.makeGame(title: "Recent", controls: [], options: [option])
        for (catalog, library) in [([older], [newer]), ([newer], [older])] {
            let presentation = CatalogPresentation(allGames: catalog, libraryGames: library, importedGames: [])
            XCTAssertEqual(presentation.recentGames, [newer])
            var settings = AppSettings.default
            settings.dismissContinuePlaying(newer)
            XCTAssertTrue(presentation.recentGames.filter { !settings.isContinuePlayingDismissed($0) }.isEmpty)
            settings.dismissedContinuePlaying.removeAll()
            XCTAssertEqual(presentation.recentGames.filter { !settings.isContinuePlayingDismissed($0) }, [newer])
        }
    }

    func testContinuePlayingDismissalPersistsAndExpiresAfterNewPlay() throws {
        var option = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil)
        option.lastPlayedDate = "2026-10-01T12:00:00Z"
        let game = Self.makeGame(title: "Recent", controls: [], options: [option])
        var settings = AppSettings.default
        XCTAssertFalse(settings.isContinuePlayingDismissed(game))
        settings.dismissContinuePlaying(game)
        let restored = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertTrue(restored.isContinuePlayingDismissed(game))
        option.lastPlayedDate = "2026-10-02T12:00:00Z"
        let replayed = Self.makeGame(title: "Recent", controls: [], options: [option])
        XCTAssertFalse(restored.isContinuePlayingDismissed(replayed))
        settings.dismissedContinuePlaying.removeAll()
        XCTAssertFalse(settings.isContinuePlayingDismissed(game))
    }

    func testContinuePlayingDismissalsAreBoundedAndIgnoreUnplayedGames() throws {
        var settings = AppSettings.default
        settings.dismissContinuePlaying(Self.makeGame(title: "Unplayed", controls: []))
        XCTAssertTrue(settings.dismissedContinuePlaying.isEmpty)
        var option = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil)
        option.lastPlayedDate = "2026-10-01T12:00:00Z"
        for index in 0..<60 {
            let game = Self.makeGame(title: "Game \(index)", controls: [], options: [option])
            settings.dismissContinuePlaying(game)
            XCTAssertTrue(settings.isContinuePlayingDismissed(game))
        }
        XCTAssertEqual(settings.dismissedContinuePlaying.count, 48)
        var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(AppSettings.default)) as? [String: Any])
        legacy.removeValue(forKey: "dismissedContinuePlaying")
        let migrated = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: legacy))
        XCTAssertTrue(migrated.dismissedContinuePlaying.isEmpty)
    }

    func testCatalogSnapshotCodecRoundTripAndCorruptCacheFallback() async throws {
        let codec = CatalogSnapshotCodec()
        let game = Self.makeGame(title: "Cached", controls: [])
        let snapshot = CachedCatalogSnapshot(schemaVersion: 1, cachedAt: 123, vpcId: "GFN-PC",
                                             allGames: [game], featuredGames: [game], libraryGames: [game])
        let encoded = await codec.encode(snapshot)
        let decoded = await codec.decode(try XCTUnwrap(encoded))
        let restored = try XCTUnwrap(decoded)
        XCTAssertEqual(restored.schemaVersion, 1)
        XCTAssertEqual(restored.cachedAt, 123)
        XCTAssertEqual(restored.vpcId, "GFN-PC")
        XCTAssertEqual(restored.allGames, [game])
        XCTAssertEqual(restored.featuredGames, [game])
        XCTAssertEqual(restored.libraryGames, [game])
        let corrupt = await codec.decode(Data("not JSON".utf8))
        XCTAssertNil(corrupt)
        let legacy = await codec.decodeLegacyLibrary(try JSONEncoder().encode([game]))
        XCTAssertEqual(legacy, [game])
        let corruptLegacy = await codec.decodeLegacyLibrary(Data("not JSON".utf8))
        XCTAssertTrue(corruptLegacy.isEmpty)
    }

    func testCatalogSnapshotCodecSkipsCancelledWork() async {
        let codec = CatalogSnapshotCodec()
        let snapshot = CachedCatalogSnapshot(schemaVersion: 1, cachedAt: 123, vpcId: "GFN-PC",
                                             allGames: [], featuredGames: [], libraryGames: [])
        let encoded = await Task {
            withUnsafeCurrentTask { $0?.cancel() }
            return await codec.encode(snapshot)
        }.value
        XCTAssertNil(encoded)
    }

    @MainActor
    func testCatalogPresentationPreservesCollectionPrecedenceAndSearchOrder() {
        let catalog = Self.makeGame(title: "Catalog", controls: [])
        let library = Self.makeGame(title: "Library", controls: [])
        let imported = Self.makeGame(title: "Imported", controls: [])
        let remote = Self.makeGame(title: "Remote", controls: [])
        let presentation = CatalogPresentation(
            allGames: [catalog, library], libraryGames: [library], importedGames: [catalog, imported]
        )
        XCTAssertEqual(presentation.catalogGames.map(\.id), [catalog.id, library.id, imported.id])
        XCTAssertEqual(presentation.visibleLibraryGames.map(\.id), [library.id, catalog.id, imported.id])
        XCTAssertEqual(presentation.matchingGames(query: "", remoteResults: [remote]), presentation.catalogGames)
        XCTAssertEqual(presentation.matchingGames(query: "cat act", remoteResults: [catalog, remote, remote]).map(\.id),
                       [catalog.id, remote.id])
        XCTAssertTrue(presentation.matchingGames(query: "cat puzzle", remoteResults: []).isEmpty)
        XCTAssertEqual(presentation.storeFilters, ["STEAM"])
        XCTAssertEqual(presentation.genreFilters, ["Action"])
    }

    @MainActor
    func testCatalogPresentationRecentGamesUseNewestVariantAndStableTies() {
        var olderOption = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil)
        olderOption.lastPlayedDate = "2026-10-01T12:00:00Z"
        var newerOption = GameLaunchOption(storefront: "EPIC", appId: "2", supportedControls: nil)
        newerOption.lastPlayedDate = "2026-10-02T12:00:00Z"
        let newest = Self.makeGame(title: "Newest", controls: [], options: [olderOption, newerOption])
        let tied = Self.makeGame(title: "Tied", controls: [], options: [newerOption])
        let older = Self.makeGame(title: "Older", controls: [], options: [olderOption])
        var blankOption = olderOption
        blankOption.lastPlayedDate = " \n "
        let unplayed = Self.makeGame(title: "Unplayed", controls: [], options: [blankOption])
        XCTAssertNil(unplayed.lastPlayedDate)
        let presentation = CatalogPresentation(
            allGames: [older, unplayed, newest], libraryGames: [tied], importedGames: []
        )
        XCTAssertEqual(presentation.recentGames.map(\.id), [tied.id, newest.id, older.id])
    }

    @MainActor
    func testCatalogGridCacheTracksFiltersSortQueryAndRemoteResults() {
        let alpha = Self.makeGame(title: "Alpha", controls: [])
        let beta = Self.makeGame(title: "Beta", controls: [])
        let remote = Self.makeGame(title: "Remote", controls: [])
        let presentation = CatalogPresentation(allGames: [beta, alpha], libraryGames: [], importedGames: [])
        XCTAssertEqual(presentation.gridGames(query: "", remoteResults: [], stores: [], genres: [], sort: .popular),
                       [beta, alpha])
        XCTAssertEqual(presentation.gridGames(query: "", remoteResults: [], stores: [], genres: [], sort: .title),
                       [alpha, beta])
        XCTAssertEqual(presentation.gridGames(query: "", remoteResults: [], stores: ["STEAM"], genres: ["Action"], sort: .title),
                       [alpha, beta])
        XCTAssertTrue(presentation.gridGames(query: "", remoteResults: [], stores: ["EPIC"], genres: [], sort: .title).isEmpty)
        XCTAssertTrue(presentation.gridGames(query: "", remoteResults: [], stores: [], genres: ["Puzzle"], sort: .title).isEmpty)
        XCTAssertEqual(presentation.gridGames(query: "alpha", remoteResults: [], stores: [], genres: [], sort: .popular), [alpha])
        XCTAssertEqual(presentation.gridGames(query: "alpha", remoteResults: [remote], stores: [], genres: [], sort: .popular),
                       [alpha, remote])
        XCTAssertEqual(presentation.gridGames(query: "beta", remoteResults: [], stores: [], genres: [], sort: .popular), [beta])
        XCTAssertEqual(presentation.gridGames(query: "", remoteResults: [], stores: [], genres: [], sort: .lastPlayed), [beta, alpha])
    }

    @MainActor
    func testCatalogPresentationIsReusedUntilCatalogInputsChange() {
        let store = OpenNOWStore()
        let initial = store.catalogPresentation
        store.controllerConnected.toggle()
        store.settings.favoriteGameIds = ["missing"]
        store.searchText = "a"
        XCTAssertTrue(store.catalogPresentation === initial)
        XCTAssertEqual(store.filteredCatalogGames,
                       initial.matchingGames(query: "a", remoteResults: []))
        #if DEBUG
        store.installDebugStorePreview()
        let updated = store.catalogPresentation
        XCTAssertFalse(updated === initial)
        XCTAssertFalse(updated.catalogGames.isEmpty)
        store.searchText = "not a matching title"
        XCTAssertTrue(store.filteredCatalogGames.isEmpty)
        store.searchText = ""
        XCTAssertEqual(store.filteredCatalogGames, updated.catalogGames)
        XCTAssertTrue(store.catalogPresentation === updated)
        #endif
    }

    func testSessionRoutingPrefersWebRTCOverEarlierRTSPAndPreservesPort() throws {
        let session: [String: Any] = ["connectionInfo": [
            ["usage": 14, "resourcePath": "rtsps://native.example:322", "appLevelProtocol": 6],
            ["usage": "14", "ip": "203.0.113.7", "resourcePath": "https://rtc.example:8443/nvst/"],
            ["usage": 16, "resourcePath": "rtsps://other.example:322"]
        ]]
        let route = try XCTUnwrap(SessionConnectionPolicy.resolve(session: session, fallbackHost: nil))
        XCTAssertEqual(route.url, "wss://rtc.example:8443/nvst/")
        XCTAssertFalse(route.requiresNativeTransport)
        XCTAssertEqual(route.server, "rtc.example:8443")
        XCTAssertEqual(route.allocationHost, "203.0.113.7")
    }

    func testNativeAllocationSelectsNativeWithoutChangingSavedPreference() throws {
        for connection: [String: Any] in [
            ["usage": 14, "resourcePath": "rtsps://native.example:322"],
            ["usage": 14, "appLevelProtocol": 6, "resourcePath": "wss://native.example/nvst/"],
            ["usage": 16, "ip": "native.example", "resourcePath": "/nvst/", "port": 49003]
        ] {
            let route = try XCTUnwrap(SessionConnectionPolicy.resolve(session: ["connectionInfo": [connection]], fallbackHost: nil))
            XCTAssertTrue(route.requiresNativeTransport)
            var session = Self.makeActiveSession(game: Self.makeGame(title: "Native", controls: []), status: 3)
            session.nativeTransportRequired = route.requiresNativeTransport
            var settings = AppSettings.default
            settings.experimentalNativeNVSTEnabled = false
            XCTAssertTrue(session.usesNativeTransport(settings: settings))
            XCTAssertFalse(settings.experimentalNativeNVSTEnabled)
            let restored = try JSONDecoder().decode(ActiveSession.self, from: JSONEncoder().encode(session))
            XCTAssertEqual(restored.nativeTransportRequired, true)
        }
        let oldSession = Self.makeActiveSession(game: Self.makeGame(title: "Legacy", controls: []), status: 3)
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(oldSession)) as? [String: Any])
        json.removeValue(forKey: "nativeTransportRequired")
        let restored = try JSONDecoder().decode(ActiveSession.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertNil(restored.nativeTransportRequired)
    }

    func testSessionRoutingSkipsMalformedEntriesAndKeepsRelativeSignalingOn443() throws {
        let route = try XCTUnwrap(SessionConnectionPolicy.resolve(session: ["connectionInfo": [
            ["usage": 14, "resourcePath": "wss://user:password@bad.example/nvst/"],
            ["usage": 14, "resourcePath": "wss://bad.example:99999/nvst/"],
            ["usage": 14, "ip": "2001:db8::1", "port": 49003, "resourcePath": "/nvst/"]
        ]], fallbackHost: nil))
        XCTAssertEqual(URLComponents(string: route.url)?.port, 443)
        XCTAssertFalse(route.requiresNativeTransport)
        XCTAssertNil(SessionConnectionPolicy.resolve(session: ["connectionInfo": [NSNull(), 3]], fallbackHost: "seat.example"))
        XCTAssertNil(SessionConnectionPolicy.resolve(session: [:], fallbackHost: "seat.example"))
    }

    /// The stream is presented by UIKit, where the SwiftUI scene phase reaches it at launch and
    /// never again. Leaving and returning must still be seen, from the app's own notifications.
    @MainActor
    func testTheStreamSeesTheAppLeaveAndReturn() {
        var session = Self.makeActiveSession(game: Self.makeGame(title: "Away", controls: []), status: 3)
        session.nativeTransportRequired = true
        session.nativeRtspsEndpoints = ["rtsps://native.example:322"]
        var settings = AppSettings.default
        // Fails before any connection is attempted, so the test never touches the network.
        settings.experimentalNativeNVSTEnabled = false
        let coordinator = NativeStreamCoordinator(
            session: session, settings: settings, membershipTier: "FREE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: { _ in },
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Test")) }, onClose: {}, onRetry: nil)
        coordinator.start(viewportSize: CGSize(width: 844, height: 390))
        XCTAssertEqual(coordinator.interruptionPhase, .none)
        let center = NotificationCenter.default
        // Control Center or a pulled-down notification only resigns active: not leaving.
        center.post(name: UIApplication.willResignActiveNotification, object: nil)
        XCTAssertEqual(coordinator.interruptionPhase, .none)
        center.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
        XCTAssertEqual(coordinator.interruptionPhase, .away)
        center.post(name: UIApplication.willEnterForegroundNotification, object: nil)
        center.post(name: UIApplication.didBecomeActiveNotification, object: nil)
        XCTAssertEqual(coordinator.interruptionPhase, .returned)
        // Once the stream has stopped it no longer follows the app.
        coordinator.stop()
        center.post(name: UIApplication.didEnterBackgroundNotification, object: nil)
        XCTAssertEqual(coordinator.interruptionPhase, .returned)
    }

    @MainActor
    func testDisabledNativePreferenceRejectsNativeOnlyAllocationBeforeStartup() throws {
        var session = Self.makeActiveSession(game: Self.makeGame(title: "Transport", controls: []), status: 3)
        session.nativeTransportRequired = true
        session.nativeRtspsEndpoints = ["rtsps://native.example:322"]
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = false
        let error = try XCTUnwrap(session.transportPreferenceError(settings: settings))
        XCTAssertTrue(error.contains("disabled"))
        XCTAssertTrue(error.contains("WebRTC"))
        let coordinator = NativeStreamCoordinator(
            session: session, settings: settings, membershipTier: "FREE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: { _ in },
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Test")) }, onClose: {}, onRetry: nil)
        defer { coordinator.stop() }
        coordinator.start(viewportSize: CGSize(width: 844, height: 390))
        XCTAssertEqual(coordinator.statusText, "Stream failed")
        XCTAssertEqual(coordinator.detailText, error)
        XCTAssertFalse(coordinator.retryAvailable)

        settings.experimentalNativeNVSTEnabled = true
        XCTAssertNil(session.transportPreferenceError(settings: settings))
        settings.experimentalNativeNVSTEnabled = false
        for required: Bool? in [nil, false] {
            session.nativeTransportRequired = required
            XCTAssertNil(session.transportPreferenceError(settings: settings))
            XCTAssertFalse(session.usesNativeTransport(settings: settings))
        }
    }

    @MainActor
    func testReopenUsesSavedTransportPreferenceWithoutChangingActiveGameProfile() {
        let defaults = UserDefaults.standard
        let keys = ["OpenNOW.iOS.settings", "OpenNOW.iOS.activeSession", "OpenNOW.iOS.activeStreamSettings"]
        let saved = keys.map { defaults.data(forKey: $0) }
        defer {
            for (key, value) in zip(keys, saved) {
                if let value { defaults.set(value, forKey: key) }
                else { defaults.removeObject(forKey: key) }
            }
        }
        let store = OpenNOWStore()
        store.settings.experimentalNativeNVSTEnabled = true
        store.settings.maxBitrateMbps = 42
        store.installDebugQueuePreview(position: 1, isSettingUp: true)
        let active = store.currentStreamerSettings
        XCTAssertTrue(active.experimentalNativeNVSTEnabled)
        store.settings.experimentalNativeNVSTEnabled = false
        store.settings.maxBitrateMbps = 17
        var expected = active
        expected.experimentalNativeNVSTEnabled = false
        XCTAssertEqual(store.requestedReopenSettings, expected)
        XCTAssertEqual(store.currentStreamerSettings, active)
        XCTAssertTrue(store.diagnosticsReport.contains("transport.savedNativeEnabled=false activeNativeEnabled=true"))
        store.settings.experimentalNativeNVSTEnabled = true
        XCTAssertEqual(store.requestedReopenSettings, active)
    }

    func testSessionMediaSkipsMalformedEntriesAndNeverUsesRTSPControl() {
        let media = SessionConnectionPolicy.mediaEndpoint(session: ["connectionInfo": [
            ["usage": 2, "ip": "0.0.0.0", "port": 49003],
            ["usage": 2, "ip": "media.example", "port": 99999],
            ["usage": 14, "resourcePath": "rtsps://control.example:322", "port": 322],
            ["usage": "17", "appLevelProtocol": 6, "ip": "bundle.example", "port": "49005"]
        ]])
        XCTAssertEqual(media.ip, "bundle.example")
        XCTAssertEqual(media.port, 49005)
        XCTAssertNil(SessionConnectionPolicy.mediaEndpoint(session: ["connectionInfo": [
            ["usage": 14, "resourcePath": "rtsps://control.example:322", "port": 322]
        ]]).ip)
    }

    func testSessionMediaFallbackPrioritizesHigherPortInEitherAllocationOrder() throws {
        let signaling: [String: Any] = ["usage": 14, "ip": "203.0.113.10", "port": 443, "resourcePath": "/nvst/"]
        let media: [String: Any] = ["usage": "14", "ip": "203.0.113.11", "port": "49003", "resourcePath": "/nvst/"]
        for connections in [[signaling, media], [media, signaling]] {
            let session: [String: Any] = ["connectionInfo": connections]
            let endpoint = SessionConnectionPolicy.mediaEndpoint(session: session)
            XCTAssertEqual(endpoint.ip, "203.0.113.11")
            XCTAssertEqual(endpoint.port, 49003)
            let route = try XCTUnwrap(SessionConnectionPolicy.resolve(session: session, fallbackHost: nil))
            XCTAssertEqual(URLComponents(string: route.url)?.port, 443)
            let candidate = NativeStreamSDP.rewriteIceCandidateEndpoint(
                "candidate:1 1 udp 2122260223 100.96.10.4 47998 typ host",
                mediaIP: endpoint.ip, mediaPort: endpoint.port)
            XCTAssertEqual(candidate, "candidate:1 1 udp 2122260223 203.0.113.11 49003 typ host")
        }
    }

    func testSessionMediaExplicitVideoAndBundleTakePriorityOverFallbackPorts() {
        let fallback: [String: Any] = ["usage": 14, "ip": "203.0.113.10", "port": 59000]
        let bundle: [String: Any] = ["usage": 17, "ip": "203.0.113.11", "port": 18342]
        let video: [String: Any] = ["usage": 2, "ip": "203.0.113.12", "port": 13334]
        let videoEndpoint = SessionConnectionPolicy.mediaEndpoint(session: ["connectionInfo": [fallback, bundle, video]])
        XCTAssertEqual(videoEndpoint.ip, "203.0.113.12")
        XCTAssertEqual(videoEndpoint.port, 13334)
        let bundleEndpoint = SessionConnectionPolicy.mediaEndpoint(session: ["connectionInfo": [fallback, bundle]])
        XCTAssertEqual(bundleEndpoint.ip, "203.0.113.11")
        XCTAssertEqual(bundleEndpoint.port, 18342)
    }

    func testSessionMediaFallbackSkipsNativeAndInvalidHigherPorts() {
        let endpoint = SessionConnectionPolicy.mediaEndpoint(session: ["connectionInfo": [
            ["usage": 14, "ip": "203.0.113.10", "port": 443],
            ["usage": 14, "ip": "203.0.113.11", "port": 65000, "appLevelProtocol": 6],
            ["usage": 14, "ip": "203.0.113.12", "port": 64000, "resourcePath": "rtsps://control.example:64000"],
            ["usage": 14, "ip": "203.0.113.13", "port": 99999],
            ["usage": 14, "ip": "0.0.0.0", "port": 60000],
            ["usage": 14, "ip": "203.0.113.14", "port": 49003]
        ]])
        XCTAssertEqual(endpoint.ip, "203.0.113.14")
        XCTAssertEqual(endpoint.port, 49003)
    }

    func testSignInURLKeepsPathAndEncodesPairingValues() throws {
        let url = try XCTUnwrap(SessionConnectionPolicy.signInURL(base: "wss://seat.example:8443/nvst/?old=1",
            peerName: "peer&name", sessionID: "session&other=1"))
        let components = try XCTUnwrap(URLComponents(url: url, resolvingAgainstBaseURL: false))
        XCTAssertEqual(components.path, "/nvst/sign_in")
        XCTAssertEqual(components.port, 8443)
        XCTAssertEqual(components.queryItems?.first(where: { $0.name == "pairing_id" })?.value, "session&other=1")
        XCTAssertEqual(components.queryItems?.count, 4)
        XCTAssertNil(SessionConnectionPolicy.signInURL(base: "rtsps://seat.example:322", peerName: "p", sessionID: "s"))
    }

    func testUntrustedSessionNumbersAndControlPortsCannotTrap() {
        for value: Any in [NSNull(), true, [], [:], Double.nan, Double.infinity, Double.greatestFiniteMagnitude, "9999999999999999999999999"] {
            XCTAssertNil(SessionConnectionPolicy.integer(value), "Unexpected integer for \(value)")
        }
        XCTAssertEqual(SessionConnectionPolicy.integer(" 3 "), 3)
        XCTAssertEqual(SessionConnectionPolicy.integer(3.0), 3)
        for port in ["0", "-1", "65536", "9999999999"] {
            XCTAssertNil(NvstRtspEndpoints.parse(endpoint: "rtsps://seat.example:\(port)"))
        }
        XCTAssertEqual(NvstRtspEndpoints.parse(endpoint: "rtsps://seat.example:322")?.port, 322)
    }

    func testSetupProgressCapsBeforeCompletionAndSetupHidesStaleQueuePosition() {
        XCTAssertEqual(SessionSetupProgress.fraction(elapsed: -1), 0)
        XCTAssertEqual(SessionSetupProgress.fraction(elapsed: 6), 0.45, accuracy: 0.0001)
        XCTAssertEqual(SessionSetupProgress.fraction(elapsed: 12), 0.9)
        XCTAssertEqual(SessionSetupProgress.fraction(elapsed: 600), 0.9)
        XCTAssertEqual(SessionSetupProgress.fraction(elapsed: .nan), 0)
        var session = Self.makeActiveSession(game: Self.makeGame(title: "Setup", controls: []), status: 1)
        session.seatSetupStep = 3
        session.queuePosition = 1
        XCTAssertTrue(QueueSessionPhase.isPastQueue(session))
        session.queuePosition = 4
        XCTAssertFalse(QueueSessionPhase.isPastQueue(session))
    }

    @MainActor
    func testConnectionDiagnosticsRemainBoundedAndRedactedAfterStop() {
        let diagnostics = StreamConnectionDiagnostics(capacity: 2)
        let first = diagnostics.begin(endpoint: "wss://seat.example/nvst/?token=secret")
        let second = diagnostics.begin(endpoint: "wss://other.example/nvst/?pairing_id=private-session")
        diagnostics.update(second) { $0.offers = 1; $0.stage = "local_stop" }
        diagnostics.failure(second, error: NSError(domain: NSURLErrorDomain, code: NSURLErrorCancelled))
        let third = diagnostics.begin(endpoint: "wss://last.example/nvst/")
        diagnostics.failure(third, error: NSError(domain: NSURLErrorDomain, code: -1005))
        diagnostics.update(first) { $0.stage = "stale_callback" }
        XCTAssertEqual(diagnostics.attempts.count, 2)
        XCTAssertEqual(diagnostics.attempts.first?.stage, "local_stop")
        let export = diagnostics.export()
        XCTAssertTrue(export.contains("code=-1005"))
        for secret in ["token=", "secret", "pairing_id", "private-session", "stale_callback"] {
            XCTAssertFalse(export.contains(secret))
        }
    }

    @MainActor
    func testNativeConnectionFailureRetainsItsLastSafeStage() {
        let diagnostics = StreamConnectionDiagnostics()
        let id = diagnostics.begin(endpoint: "rtsps://seat.example:322")
        diagnostics.update(id) { $0.stage = "nvst_\(NvstRtspStage.upgrading.rawValue)" }
        diagnostics.failure(id, error: NvstRtspConnection.ConnectionError.timedOut("CONNECT/UPGRADE"))
        XCTAssertEqual(diagnostics.attempts.first?.stage, "failed")
        XCTAssertTrue(diagnostics.export().contains("at=nvst_WebSocket upgrade"))
        XCTAssertFalse(diagnostics.export().contains("x-nv-sessionid"))
    }

    func testQueueFreshnessRejectsExpiredFutureAndInvalidSourceTimestamps() {
        let now: TimeInterval = 1_800_000_000
        XCTAssertTrue(PrintedWasteQueueFreshness.isFresh(now - 1800, now: now))
        XCTAssertFalse(PrintedWasteQueueFreshness.isFresh(now - 1801, now: now))
        XCTAssertFalse(PrintedWasteQueueFreshness.isFresh(now + 1, now: now))
        XCTAssertFalse(PrintedWasteQueueFreshness.isFresh(0, now: now))
        XCTAssertFalse(PrintedWasteQueueFreshness.isFresh(.nan, now: now))
    }

    @MainActor
    func testEndingSessionClearsMediaAndCancelsDelayedReopen() async throws {
        let store = OpenNOWStore()
        store.signOutAll()
        store.installDebugQueuePreview(position: 1)
        store.installDebugQueuePreview(position: 1, isSettingUp: true)
        XCTAssertNil(store.displayQueuePosition)
        store.streamSession = store.activeSession
        store.scheduleStreamerReopen()
        await store.endSession()
        XCTAssertNil(store.streamSession)
        XCTAssertNil(store.activeSession)
        XCTAssertFalse(store.showStreamLoading)
        XCTAssertFalse(store.canReopenStreamer)
        try await Task.sleep(for: .seconds(1))
        XCTAssertNil(store.activeSession)
        XCTAssertNil(store.streamSession)
    }

    @MainActor
    func testCancelledResumeDoesNotScheduleANewSessionTask() async throws {
        let store = OpenNOWStore()
        store.signOutAll()
        let candidate = RemoteSessionCandidate(id: "cancelled", appId: "game", status: 3,
            serverIp: nil, streamSettingsSignature: nil, resolution: nil, fps: nil)
        let cancelled = Task { @MainActor in
            await Task.yield()
            XCTAssertTrue(Task.isCancelled)
            store.scheduleResume(candidate: candidate)
        }
        cancelled.cancel()
        await cancelled.value
        try await Task.sleep(for: .milliseconds(30))
        XCTAssertFalse(store.isLaunchingSession)
        XCTAssertNil(store.lastError, "A cancelled parent must not spawn an uncancelled resume task")
    }

    func testControllerShortcutsPersistWithoutChangingSavedRumbleGain() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertEqual(legacy.controllerShortcuts.action(for: "Button A"), .none)
        var settings = legacy
        settings.controllerRumbleStrength = 48
        settings.controllerShortcuts.firstButton = "Back Left Button 0"
        settings.controllerShortcuts.secondButton = "Back Right Button 0"
        let restored = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(restored.controllerShortcuts.action(for: "Back Left Button 0"), .controls)
        XCTAssertEqual(restored.controllerShortcuts.action(for: "Back Right Button 0"), .stats)
        XCTAssertEqual(restored.controllerShortcuts.action(for: ""), .none)
        XCTAssertEqual(restored.controllerRumbleStrength, 48)
        XCTAssertEqual(NativeStreamControllerRumbleGain.label(48), "75%")
    }

    func testControllerHUDDirectionRejectsDriftAndInvalidAxes() {
        XCTAssertNil(NativeStreamControllerHUDRouting.direction(x: 0.59, y: 0.1))
        XCTAssertNil(NativeStreamControllerHUDRouting.direction(x: .nan, y: 1))
        XCTAssertNil(NativeStreamControllerHUDRouting.direction(x: 1, y: .infinity))
        XCTAssertEqual(NativeStreamControllerHUDRouting.direction(x: -0.8, y: 0.2), .left)
        XCTAssertEqual(NativeStreamControllerHUDRouting.direction(x: 0.7, y: -1), .down)
        XCTAssertEqual(NativeStreamControllerHUDRouting.direction(x: 0, y: 1), .up)
    }

    func testControllerHUDReleasesGameControlsWhileKeepingControllerConnected() {
        let held = NativeStreamGamepadState(controllerId: 2, buttons: 0xffff, leftTrigger: 255,
            rightTrigger: 255, leftStickX: 32767, leftStickY: -32767,
            rightStickX: 1000, rightStickY: -1000, connected: true)
        let neutral = NativeStreamControllerHUDRouting.gameState(held, captured: true)
        XCTAssertEqual(neutral.controllerId, 2)
        XCTAssertTrue(neutral.connected)
        XCTAssertEqual(neutral.buttons, 0)
        XCTAssertEqual(neutral.leftTrigger, 0)
        XCTAssertEqual(neutral.rightTrigger, 0)
        XCTAssertEqual(neutral.leftStickX, 0)
        XCTAssertEqual(neutral.leftStickY, 0)
        XCTAssertEqual(neutral.rightStickX, 0)
        XCTAssertEqual(neutral.rightStickY, 0)
        XCTAssertEqual(NativeStreamControllerHUDRouting.gameState(held, captured: false), held)
        let disconnected = NativeStreamGamepadState(controllerId: 2, buttons: 0, leftTrigger: 0,
            rightTrigger: 0, leftStickX: 0, leftStickY: 0, rightStickX: 0, rightStickY: 0, connected: false)
        XCTAssertEqual(NativeStreamControllerHUDRouting.gameState(disconnected, captured: true), disconnected)
    }

    @MainActor
    func testControllerHUDNavigationSkipsDisabledAndAdjustsSlider() {
        let nav = NativeStreamControllerHUDNavigator()
        let first = UUID(), disabled = UUID(), slider = UUID()
        var activations = 0
        var value = 50.0
        nav.register(first, enabled: true, activate: { activations += 1 }, adjust: nil)
        nav.register(disabled, enabled: false, activate: { XCTFail("Disabled control activated") }, adjust: nil)
        nav.register(slider, enabled: true, activate: {}, adjust: { value += $0 })
        nav.updatePositions([first: CGRect(x: 0, y: 0, width: 100, height: 20),
            disabled: CGRect(x: 0, y: 30, width: 100, height: 20),
            slider: CGRect(x: 0, y: 60, width: 100, height: 20)])
        nav.handle(.down)
        XCTAssertEqual(nav.selected, first)
        nav.handle(.activate)
        XCTAssertEqual(activations, 1)
        nav.handle(.down)
        XCTAssertEqual(nav.selected, slider)
        nav.handle(.right)
        XCTAssertEqual(value, 51)
        nav.handle(.left)
        XCTAssertEqual(value, 50)
        nav.remove(slider)
        XCTAssertNil(nav.selected)
        nav.handle(.activate)
        XCTAssertEqual(nav.selected, first)
        XCTAssertEqual(activations, 1, "Selecting after a page change must not activate a control")
    }

    @MainActor
    func testGameDetailsUsesNativeZoomOnFirstPresentationAndClearsSourceAfterDismissal() async throws {
        guard #available(iOS 18, *) else { throw XCTSkip("Native zoom requires iOS 18") }
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let store = OpenNOWStore()
        let driver = GameDetailsPresentationTestDriver()
        let game = OpenNOWStore.debugStorePreviewGames[1]
        let sourceID = UUID()
        let host = UIHostingController(rootView: GameDetailsPresentationTestRoot(
            driver: driver, store: store, game: game, sourceID: sourceID
        ))
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil; previousKeyWindow?.makeKeyAndVisible() }
        try await Task.sleep(for: .milliseconds(500))
        let activate = try XCTUnwrap(driver.activate)
        activate()
        try await Task.sleep(for: .milliseconds(900))
        let presentation = try XCTUnwrap(host.presentedViewController)
        XCTAssertNotNil(presentation.preferredTransition, "The first presentation must receive its native zoom transition")
        XCTAssertEqual(driver.registry?.sourceID(for: game), sourceID)
        driver.selectedGame = nil
        // Native zoom dismissal completes asynchronously; wait for its lifecycle callback,
        // rather than assuming the iPad's animation will finish at the iPhone's timing.
        for _ in 0..<50 {
            if host.presentedViewController == nil, driver.registry?.origin == nil { break }
            try await Task.sleep(for: .milliseconds(100))
        }
        XCTAssertNil(host.presentedViewController)
        XCTAssertNil(driver.registry?.origin)
    }

    func testHeroProgressKeepsCircularEndsThroughoutFill() {
        let bounds = CGRect(x: 0, y: 0, width: 28, height: 6)
        for (progress, width): (CGFloat, CGFloat) in [(0, 6), (0.5, 17), (1, 28)] {
            let path = HeroPageProgressFill(progress: progress).path(in: bounds)
            XCTAssertEqual(path.boundingRect.width, width, accuracy: 0.001)
            XCTAssertEqual(path.boundingRect.height, 6, accuracy: 0.001)
            XCTAssertTrue(path.contains(CGPoint(x: width - 3, y: 0.25)))
            XCTAssertFalse(path.contains(CGPoint(x: width - 0.25, y: 0.25)), "The right end must remain rounded")
            XCTAssertFalse(path.contains(CGPoint(x: 0.25, y: 0.25)), "The left end must remain rounded")
        }
    }

    @MainActor
    func testStorePlayUsesSavedLauncherAndOtherwiseAsksForChoice() {
        let steam = GameLaunchOption(storefront: "STEAM", appId: "101", supportedControls: nil,
            libraryStatus: "PLATFORM_SYNC", lastPlayedDate: "2026-10-03T14:00:00Z")
        let epic = GameLaunchOption(storefront: "EPIC", appId: "202", supportedControls: nil,
            libraryStatus: "NOT_OWNED")
        let game = Self.makeGame(title: "Store Launch Choice Test", controls: [], options: [steam, epic])
        let store = OpenNOWStore()
        store.settings.defaultGameVariantIds.removeValue(forKey: game.id)
        XCTAssertEqual(store.launchChoice(for: game), .chooseLauncher)
        store.settings.defaultGameVariantIds[game.id] = epic.id
        XCTAssertEqual(store.launchChoice(for: game), .launch(epic))
        XCTAssertEqual(game.lastPlayedDate, steam.lastPlayedDate)
        XCTAssertEqual(game.ownedStorefronts, ["STEAM"])
    }

    func testStoreLinksRequireHTTPSAndOldLauncherCacheStillDecodes() throws {
        let old = Data(#"{"storefront":"STEAM","appId":"101","supportedControls":null}"#.utf8)
        let decoded = try JSONDecoder().decode(GameLaunchOption.self, from: old)
        XCTAssertNil(decoded.libraryStatus)
        XCTAssertNil(decoded.lastPlayedDate)
        XCTAssertNil(decoded.storeURL)

        var option = decoded
        option.storeURL = "https://store.steampowered.com/app/101"
        XCTAssertNotNil(option.externalStoreURL)
        option.storeURL = "http://store.steampowered.com/app/101"
        XCTAssertNil(option.externalStoreURL)
    }

    func testQueueSelectorUsesAdvertisedRegionalRoute() {
        let regions = [
            StreamRegion(name: "Southern California", url: "https://us-west.cloudmatchbeta.nvidiagrid.net/"),
            StreamRegion(name: "Southern California", url: "https://np-lax-02.cloudmatchbeta.nvidiagrid.net/")
        ]
        XCTAssertEqual(
            printedWasteRegionalURL(zoneId: "NP-LAX-02", title: "Southern California (USA)", regions: regions),
            "https://us-west.cloudmatchbeta.nvidiagrid.net/"
        )
        XCTAssertNil(printedWasteRegionalURL(zoneId: "NPA-LAX-02", title: "Southern California", regions: regions))
        XCTAssertNil(printedWasteRegionalURL(zoneId: "NP-LAX-02", title: "Unknown", regions: regions))
    }

    func testQueueRecommendationFallsBackToLowestPingWhenAllRoutesAreSlow() {
        func zone(_ id: String, queue: Int, ping: Int) -> PrintedWasteZone {
            PrintedWasteZone(
                id: id, title: id, region: "US", regionLabel: "North America",
                queuePosition: queue, etaMs: nil, zoneUrl: "https://example.com/\(id)",
                pingMs: ping, isMeasuring: false, regionSuffix: "US", gpuTier: nil
            )
        }
        let slower = zone("NP-A", queue: 1, ping: 160)
        let faster = zone("NP-B", queue: 30, ping: 110)
        XCTAssertEqual(recommendedPrintedWasteZone(in: [slower, faster])?.id, faster.id)
    }

    @MainActor
    func testQueueDisplayHoldsLowestPositionAndSignOutClearsSession() {
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 18)
        XCTAssertEqual(store.displayQueuePosition, 18)
        store.installDebugQueuePreview(position: 21)
        XCTAssertEqual(store.displayQueuePosition, 18)
        store.installDebugQueuePreview(position: 12)
        XCTAssertEqual(store.displayQueuePosition, 12)
        store.signOutAll()
        XCTAssertNil(store.activeSession)
        XCTAssertNil(store.displayQueuePosition)
        XCTAssertTrue(store.savedAccounts.isEmpty)
    }

    @MainActor
    func testVirtualStickCancellationAndInterruptionReleaseAxesWithoutClicking() {
        var vector = CGPoint.zero
        var clicks: [Bool] = []
        let stick = NativeStreamVirtualStickTouchControl(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        stick.changed = { vector = CGPoint(x: $0, y: $1) }
        stick.pressed = { clicks.append($0) }
        stick.beginTouch(at: CGPoint(x: 50, y: 50))
        stick.moveTouch(to: CGPoint(x: 100, y: 50))
        XCTAssertEqual(vector.x, 1, accuracy: 0.001)
        stick.endTouch(cancelled: true)
        XCTAssertEqual(vector, .zero)
        XCTAssertTrue(clicks.isEmpty)
        stick.moveTouch(to: CGPoint(x: 100, y: 50))
        XCTAssertEqual(vector, .zero, "Moves from a cancelled finger must not revive its input")
        stick.beginTouch(at: CGPoint(x: 50, y: 50))
        stick.moveTouch(to: CGPoint(x: 50, y: 0))
        XCTAssertEqual(vector.y, 1, accuracy: 0.001)
        NotificationCenter.default.post(name: UIApplication.willResignActiveNotification, object: nil)
        XCTAssertEqual(vector, .zero)
        XCTAssertTrue(clicks.isEmpty)
    }

    @MainActor
    func testVirtualStickRemovalReleasesAndDynamicOriginResetsForNextTouch() async throws {
        var vector = CGPoint.zero
        var clicks: [Bool] = []
        let stick = NativeStreamVirtualStickTouchControl(frame: CGRect(x: 0, y: 0, width: 100, height: 100))
        stick.followsFinger = true
        stick.changed = { vector = CGPoint(x: $0, y: $1) }
        stick.pressed = { clicks.append($0) }
        stick.beginTouch(at: CGPoint(x: 10, y: 10))
        stick.moveTouch(to: CGPoint(x: 44, y: 10))
        XCTAssertEqual(vector.x, 1, accuracy: 0.001)
        stick.didMoveToWindow() // Detached from the hierarchy.
        XCTAssertEqual(vector, .zero)
        stick.beginTouch(at: CGPoint(x: 70, y: 80))
        XCTAssertEqual(vector, .zero, "A new finger gets a fresh dynamic origin")
        stick.endTouch(cancelled: false)
        XCTAssertEqual(clicks, [true])
        stick.endTouch(cancelled: true)
        XCTAssertEqual(clicks, [true, false])
        try await Task.sleep(nanoseconds: 90_000_000)
        XCTAssertEqual(clicks, [true, false], "An old delayed click must not survive cancellation")
    }

    @MainActor
    func testConsoleHomeAndXboxEditorRenderInTheirPresentations() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let window = try XCTUnwrap(scene.windows.first(where: \.isKeyWindow))
        let previous = window.rootViewController
        var presenter: NativeStreamPresentationController?
        defer {
            presenter?.tearDown()
            window.rootViewController = previous
        }
        let store = OpenNOWStore()
        store.installDebugStorePreview()
        store.settings.favoriteGameIds = OpenNOWStore.debugStorePreviewGames.map(\.id)
        // §5.8: Start in console mode opens the console shell on Home.
        store.settings.launchInConsoleMode = true
        let mode = ConsoleModeController()
        mode.considerStartup(ConsoleModeController.Options(store.settings))
        XCTAssertTrue(mode.prefersConsole)
        let home = ConsoleShellView(page: .constant(.home), controllers: ConsoleControllerStatus(preview: true),
                                    navigator: ConsoleFocusNavigator(), home: ConsoleHomeModel(), onTouchMode: {})
            .environmentObject(store)
            .environmentObject(CatalogControllerShortcutCoordinator())
            .openNowTheme(store.settings)
        window.rootViewController = UIHostingController(rootView: home)
        window.makeKeyAndVisible()
        try await Task.sleep(nanoseconds: 400_000_000)
        func capture(_ name: String) {
            window.layoutIfNeeded()
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            let attachment = XCTAttachment(image: image)
            attachment.name = name
            attachment.lifetime = .keepAlways
            add(attachment)
        }
        capture("Console Home")
        let editor = NativeStreamPresentationController(content: AnyView(NativeStreamTouchLayoutPreview()))
        presenter = editor
        window.rootViewController = editor
        // iPadOS refuses programmatic rotation in its windowed modes ("The current windowing mode
        // does not allow for programmatic changes to interface orientation"). The stream can then
        // only ask for landscape, so that is what it is held to there.
        final class RotationProbe { var refused = false }
        let probe = RotationProbe()
        scene.requestGeometryUpdate(.iOS(interfaceOrientations: .landscape)) { _ in probe.refused = true }
        for _ in 0..<30 {
            if scene.interfaceOrientation.isLandscape || probe.refused { break }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
        XCTAssertEqual(editor.host.supportedInterfaceOrientations, .landscape)
        if !probe.refused { XCTAssertTrue(scene.interfaceOrientation.isLandscape) }
        try await Task.sleep(nanoseconds: 300_000_000)
        capture("Xbox Layout Editor")
        editor.tearDown()
        window.rootViewController = previous
        scene.requestGeometryUpdate(.iOS(interfaceOrientations: .portrait))
        for _ in 0..<30 {
            if scene.interfaceOrientation.isPortrait { break }
            try await Task.sleep(nanoseconds: 100_000_000)
        }
    }

    @MainActor
    func testStreamHostingControllerEnforcesLandscapeAndRestoresOrientationPolicy() {
        let host = NativeStreamHostingController(rootView: AnyView(Color.black))
        StreamOrientation.setStreaming(true)
        XCTAssertEqual(StreamOrientation.supportedOrientations, .landscape)
        XCTAssertEqual(host.supportedInterfaceOrientations, .landscape)
        host.releaseSystemPreferences()
        XCTAssertFalse(StreamOrientation.isStreaming)
        XCTAssertTrue(StreamOrientation.supportedOrientations.contains(.portrait))
        XCTAssertTrue(host.supportedInterfaceOrientations.contains(.portrait))
    }

    func testLibraryIncludesOwnedCatalogVariantsWithoutAddingUnownedGames() {
        let synced = Self.makeGame(title: "Synced", controls: [])
        let owned = Self.makeGame(title: "Catalog owned", controls: [], options: [
            GameLaunchOption(storefront: "STEAM", appId: "2", supportedControls: [], libraryStatus: "NOT_OWNED"),
            GameLaunchOption(storefront: "EPIC", appId: "3", supportedControls: [], libraryStatus: "PLATFORM_SYNC")
        ])
        let unowned = Self.makeGame(title: "Not owned", controls: [], options: [
            GameLaunchOption(storefront: "STEAM", appId: "4", supportedControls: [], libraryStatus: "NOT_OWNED")
        ])
        let imported = Self.makeGame(title: "Imported", controls: [])
        let games = LibraryGameCollection.games(synced: [synced], catalog: [owned, unowned, synced],
                                                imported: [owned, imported])
        XCTAssertEqual(games.map(\.title), ["Synced", "Catalog owned", "Imported"])
    }

    func testXboxLayoutPersistsSeparatelyAndUsesOffsetSticks() throws {
        var settings = TouchSettings()
        settings.controllerPreset = .xbox
        let restored = try JSONDecoder().decode(TouchSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(restored, settings)
        XCTAssertTrue(restored.controllerPreset.usesIndependentControls)
        let left = NativeStreamPresetControl.leftStick.point(for: .xbox)
        let right = NativeStreamPresetControl.rightStick.point(for: .xbox)
        XCTAssertLessThan(left.y, right.y)
        XCTAssertEqual(NativeStreamPresetControl.a.button, .a)
        XCTAssertNotEqual(NativeStreamPresetControl.a.layoutID(for: .xbox),
                          NativeStreamPresetControl.a.layoutID(for: .geForceNOW))
        XCTAssertEqual(NativeStreamPresetControl.a.layoutID(for: .geForceNOW), "geForceNOW.a",
                       "Existing saved positions must retain their keys")
    }

    @MainActor
    func testQuickVirtualButtonTapSurvivesHostPollingAndReleases() async throws {
        var events: [Bool] = []
        let button = NativeStreamVirtualButtonTouchControl(frame: .zero)
        button.pressed = { events.append($0) }
        button.sendActions(for: .touchDown)
        button.sendActions(for: .touchUpInside)
        XCTAssertEqual(events, [true], "A quick tap must not send down/up in the same host poll")
        try await Task.sleep(nanoseconds: 90_000_000)
        XCTAssertEqual(events, [true, false])
        XCTAssertFalse(button.isPressed)
    }

    @MainActor
    func testVirtualButtonHoldOutsideReleaseAndCancellation() async throws {
        var events: [Bool] = []
        let button = NativeStreamVirtualButtonTouchControl(frame: .zero)
        button.pressed = { events.append($0) }
        button.sendActions(for: .touchDown)
        try await Task.sleep(nanoseconds: 70_000_000)
        XCTAssertEqual(events, [true], "Holding must not auto-release or repeat")
        button.sendActions(for: .touchUpOutside)
        XCTAssertEqual(events, [true, false])
        button.sendActions(for: .touchDown)
        button.sendActions(for: .touchCancel)
        XCTAssertEqual(events, [true, false, true, false], "Cancellation releases immediately")
        button.sendActions(for: .touchDown)
        button.sendActions(for: .touchUpInside)
        button.isEnabled = false
        let afterDisable = events
        try await Task.sleep(nanoseconds: 90_000_000)
        XCTAssertEqual(events, afterDisable, "Disabled controls must not retain a delayed release")
        XCTAssertFalse(button.isPressed)
    }

    @MainActor
    func testSecondVirtualButtonTapDoesNotInheritFirstRelease() async throws {
        var events: [Bool] = []
        let button = NativeStreamVirtualButtonTouchControl(frame: .zero)
        button.pressed = { events.append($0) }
        button.sendActions(for: .touchDown)
        button.sendActions(for: .touchUpInside)
        button.sendActions(for: .touchDown)
        XCTAssertEqual(events, [true, false, true])
        try await Task.sleep(nanoseconds: 90_000_000)
        XCTAssertTrue(button.isPressed, "The old tap must not release the second held press")
        XCTAssertEqual(events, [true, false, true])
        button.sendActions(for: .touchUpInside)
        XCTAssertEqual(events, [true, false, true, false])
    }

    @MainActor
    func testSimultaneousVirtualButtonsReleaseIndependentlyAlongsideStick() async throws {
        let bridge = NativeStreamInputBridge()
        bridge.configure(protocolVersion: 2, partiallyReliableGamepadMask: 0)
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        bridge.setVirtualControllerEnabled(true)
        bridge.setVirtualStick(.left, x: 0.5, y: 0)
        let a = NativeStreamVirtualButtonTouchControl(frame: .zero)
        let b = NativeStreamVirtualButtonTouchControl(frame: .zero)
        a.pressed = { bridge.setVirtualButton(.a, pressed: $0) }
        b.pressed = { bridge.setVirtualButton(.b, pressed: $0) }
        a.sendActions(for: .touchDown)
        b.sendActions(for: .touchDown)
        let combined = try XCTUnwrap(sink.reliablePackets.last)
        func value(_ data: Data, at offset: Int) -> UInt16 {
            UInt16(data[offset]) | (UInt16(data[offset + 1]) << 8)
        }
        XCTAssertEqual(combined.count, 38)
        XCTAssertEqual(value(combined, at: 12), 0x3000)
        XCTAssertEqual(value(combined, at: 16), 16_384)
        a.sendActions(for: .touchCancel)
        let bOnly = try XCTUnwrap(sink.reliablePackets.last)
        XCTAssertEqual(value(bOnly, at: 12), 0x2000)
        XCTAssertEqual(value(bOnly, at: 16), 16_384)
        XCTAssertTrue(b.isPressed)
        XCTAssertFalse(a.isPressed)
        b.sendActions(for: .touchUpInside)
        try await Task.sleep(nanoseconds: 90_000_000)
        let released = try XCTUnwrap(sink.reliablePackets.last)
        XCTAssertEqual(value(released, at: 12), 0)
        XCTAssertEqual(value(released, at: 16), 16_384)
        XCTAssertFalse(b.isPressed)
        bridge.setVirtualControllerEnabled(false)
    }

    @MainActor
    func testLiveMetalFXTogglePersistsWithoutOverwritingNewStreamSettings() throws {
        let defaults = UserDefaults.standard
        let key = "OpenNOW.iOS.settings"
        let previous = defaults.object(forKey: key)
        defer {
            if let previous { defaults.set(previous, forKey: key) }
            else { defaults.removeObject(forKey: key) }
        }
        let store = OpenNOWStore()
        var live = AppSettings.default
        live.controllerRumbleStrength = 4
        live.metal4Enabled = false
        store.settings.metal4Enabled = true
        live.metalFXUpscalingEnabled = false
        store.settings.metalFXUpscalingEnabled = true
        store.settings.preferredFPS = 120
        store.settings.preferredAspectRatio = "21:9"
        store.settings.preferredResolution = "2560x1080"
        store.settings.hdrEnabled = true
        let before = store.settings
        store.applyStreamerSettings(live)
        XCTAssertFalse(store.settings.metalFXUpscalingEnabled)
        XCTAssertEqual(store.settings.preferredFPS, before.preferredFPS)
        XCTAssertEqual(store.settings.preferredResolution, before.preferredResolution)
        XCTAssertEqual(store.settings.hdrEnabled, before.hdrEnabled)
        let saved = try JSONDecoder().decode(AppSettings.self, from: XCTUnwrap(defaults.data(forKey: key)))
        XCTAssertEqual(saved.controllerRumbleStrength, 4)
        XCTAssertFalse(saved.metal4Enabled)
        XCTAssertFalse(saved.metalFXUpscalingEnabled)
        live.controllerRumbleStrength = 24
        live.metal4Enabled = true
        live.metalFXUpscalingEnabled = true
        store.applyStreamerSettings(live)
        let savedOn = try JSONDecoder().decode(AppSettings.self, from: XCTUnwrap(defaults.data(forKey: key)))
        XCTAssertEqual(savedOn.controllerRumbleStrength, 24)
        XCTAssertTrue(savedOn.metal4Enabled)
        XCTAssertTrue(savedOn.metalFXUpscalingEnabled)
    }

    @MainActor
    func testIPadSettingsCategoriesCanReturnToHomeRepeatedly() async throws {
        try await verifySettingsCategoriesCanReturnToHome(compact: false)
    }

    @MainActor
    func testPhoneSettingsCategoriesCanReturnToHomeRepeatedly() async throws {
        try await verifySettingsCategoriesCanReturnToHome(compact: true)
    }

    @MainActor
    private func verifySettingsCategoriesCanReturnToHome(compact: Bool) async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let store = OpenNOWStore()
        store.settings.analyticsConsentAsked = true
        store.settings.analyticsOptOut = true
        // The split view needs both size classes regular (§4.1); the phone case is compact wide.
        let host = UIHostingController(rootView: MainTabView(initialPage: .store)
            .environmentObject(store)
            .environment(\.horizontalSizeClass, compact ? .compact : .regular)
            .environment(\.verticalSizeClass, .regular))
        if #available(iOS 17.0, *) {
            host.traitOverrides.horizontalSizeClass = compact ? .compact : .regular
            host.traitOverrides.verticalSizeClass = .regular
        }
        let window = UIWindow(windowScene: scene)
        if !compact { window.frame = CGRect(x: 0, y: 0, width: 1024, height: 768) }
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil; previousKeyWindow?.makeKeyAndVisible() }
        func descendants(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(descendants) }
        func settle() async throws {
            try await Task.sleep(nanoseconds: 500_000_000)
            host.view.layoutIfNeeded()
        }
        func selectSidebarRow(_ row: Int) async throws {
            if compact {
                func controllers(_ controller: UIViewController) -> [UIViewController] {
                    [controller] + controller.children.flatMap(controllers)
                }
                let tabs = try XCTUnwrap(controllers(host).compactMap { $0 as? UITabBarController }.first)
                if #available(iOS 18.0, *), tabs.tabs.count > row {
                    let previous = tabs.selectedTab
                    let destination = tabs.tabs[row]
                    tabs.selectedTab = destination
                    tabs.delegate?.tabBarController?(tabs, didSelectTab: destination, previousTab: previous)
                } else {
                    let destination = try XCTUnwrap(tabs.viewControllers?[row])
                    tabs.selectedIndex = row
                    tabs.delegate?.tabBarController?(tabs, didSelect: destination)
                }
                try await settle()
                return
            }
            let sidebar = try XCTUnwrap(descendants(host.view).compactMap { $0 as? UICollectionView }
                .first {
                    $0.numberOfSections > 0 && $0.numberOfItems(inSection: 0) == 4
                        && $0.convert($0.bounds, to: host.view).minX < host.view.bounds.width * 0.25
                        && $0.bounds.width < host.view.bounds.width * 0.5
                })
            let index = IndexPath(item: row, section: 0)
            sidebar.delegate?.collectionView?(sidebar, didSelectItemAt: index)
            sidebar.selectItem(at: index, animated: false, scrollPosition: [])
            try await settle()
        }
        // Only bars the user can see. A tab bar may keep the tab it just left in the hierarchy,
        // hidden, and that is not the screen being shown.
        func isShown(_ view: UIView) -> Bool {
            var current: UIView? = view
            while let candidate = current {
                if candidate.isHidden || candidate.alpha < 0.01 { return false }
                current = candidate.superview
            }
            return view.window != nil
        }
        func titles() -> [String] {
            descendants(host.view).filter(isShown).compactMap { ($0 as? UINavigationBar)?.topItem?.title }
        }
        try await settle()
        XCTAssertEqual(host.traitCollection.horizontalSizeClass, compact ? .compact : .regular)
        // Tabs are Home 0, Library 1, Store 2, Settings 3 (§4.6). Session history moved from its
        // own tab into Settings › Account, so it is reached through its route.
        XCTAssertTrue(titles().contains("Home"), "Home must open first: \(titles())")
        try await selectSidebarRow(3)
        store.pendingSettingsRoute = .sessionHistory
        try await settle()
        XCTAssertNil(store.pendingSettingsRoute)
        XCTAssertTrue(titles().contains("Session History"), "Session History must open its actual page: \(titles())")
        try await selectSidebarRow(0)
        for route in [SettingsRouteTarget.general, .stream, .input, .interface, .account] {
            NSLog("[SettingsNavigationTest] opening settings for %@", String(describing: route))
            try await selectSidebarRow(3)
            // A phone tab keeps its stack, so Settings may come back on Session History.
            let settingsTitles = ["Settings", "General", "Stream", "Input", "Interface", "Account", "Session History"]
            XCTAssertTrue(titles().contains(where: settingsTitles.contains),
                          "Selection must open the actual Settings view: \(titles())")
            store.pendingSettingsRoute = route
            NSLog("[SettingsNavigationTest] pushing %@", String(describing: route))
            try await settle()
            XCTAssertNil(store.pendingSettingsRoute)
            XCTAssertTrue(titles().contains(String(describing: route).capitalized),
                          "The requested settings category must actually be pushed: \(titles())")
            try await selectSidebarRow(0)
            NSLog("[SettingsNavigationTest] home selected")
            XCTAssertTrue(titles().contains("Home") && !titles().contains(where: settingsTitles.contains),
                          "Home navigation must replace the settings stack: \(titles())")
        }
    }

    /// The floating pill must not cover the end of any page: root pages and pushed Settings
    /// pages alike scroll their last row clear of it (the 4d review found pushed forms ending
    /// under the pill).
    @MainActor
    func testPillShellPagesScrollClearOfTheNavPill() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let store = OpenNOWStore()
        store.settings.analyticsConsentAsked = true
        store.settings.analyticsOptOut = true
        let host = UIHostingController(rootView: MainTabView(initialPage: .store)
            .environmentObject(store)
            .environment(\.horizontalSizeClass, .compact)
            .environment(\.verticalSizeClass, .regular))
        if #available(iOS 17.0, *) {
            host.traitOverrides.horizontalSizeClass = .compact
            host.traitOverrides.verticalSizeClass = .regular
        }
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer { window.isHidden = true; window.rootViewController = nil; previousKeyWindow?.makeKeyAndVisible() }
        func descendants(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(descendants) }
        func controllers(_ controller: UIViewController) -> [UIViewController] {
            [controller] + controller.children.flatMap(controllers)
        }
        func isShown(_ view: UIView) -> Bool {
            var current: UIView? = view
            while let candidate = current {
                if candidate.isHidden || candidate.alpha < 0.01 { return false }
                current = candidate.superview
            }
            return view.window != nil
        }
        func settle() async throws {
            try await Task.sleep(nanoseconds: 500_000_000)
            host.view.layoutIfNeeded()
        }
        // The pill's top edge: its bar stands 8 pt above the home indicator's inset.
        let pillTop = window.bounds.height - window.safeAreaInsets.bottom
            - OpenNOWNavPill.outerBottomPadding - OpenNOWNavPill.barHeight(landscape: false)
        func assertPageClearsPill(_ page: String) {
            // The page's vertical scroll views that run down to the bottom edge, behind the pill.
            let scrollViews = descendants(host.view).compactMap { $0 as? UIScrollView }.filter { scrollView in
                guard isShown(scrollView) else { return false }
                let frame = scrollView.convert(scrollView.bounds, to: window)
                return frame.height > 200 && frame.maxY > pillTop
            }
            XCTAssertFalse(scrollViews.isEmpty, "\(page) must have a scroll view reaching the bottom")
            for scrollView in scrollViews {
                let frame = scrollView.convert(scrollView.bounds, to: window)
                let contentEnd = frame.maxY - scrollView.adjustedContentInset.bottom
                XCTAssertLessThanOrEqual(contentEnd, pillTop,
                                         "\(page): \(type(of: scrollView)) content ends under the nav pill")
            }
        }
        try await settle()
        assertPageClearsPill("Home")
        let tabs = try XCTUnwrap(controllers(host).compactMap { $0 as? UITabBarController }.first)
        if #available(iOS 18.0, *), tabs.tabs.count > 3 {
            let previous = tabs.selectedTab
            tabs.selectedTab = tabs.tabs[3]
            tabs.delegate?.tabBarController?(tabs, didSelectTab: tabs.tabs[3], previousTab: previous)
        } else {
            tabs.selectedIndex = 3
            tabs.delegate?.tabBarController?(tabs, didSelect: try XCTUnwrap(tabs.viewControllers?[3]))
        }
        try await settle()
        assertPageClearsPill("Settings")
        for route in [SettingsRouteTarget.input, .stream, .sessionHistory] {
            store.pendingSettingsRoute = route
            try await settle()
            assertPageClearsPill("Settings › \(route)")
        }
        // The keyboard hides the pill, and the page gives the space back.
        XCTAssertGreaterThanOrEqual(tabs.additionalSafeAreaInsets.bottom,
                                    OpenNOWNavPill.barHeight(landscape: false) + OpenNOWNavPill.outerBottomPadding)
        NotificationCenter.default.post(name: UIResponder.keyboardWillShowNotification, object: nil)
        try await settle()
        XCTAssertEqual(tabs.additionalSafeAreaInsets.bottom, 0, "A hidden pill must not keep its space")
        NotificationCenter.default.post(name: UIResponder.keyboardWillHideNotification, object: nil)
        try await settle()
        assertPageClearsPill("Settings › sessionHistory after the keyboard")
    }

    func testControllerRumbleGainPreservesZeroAndCapsAmplifiedOutput() {
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0, multiplier: 8), 0)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.066, multiplier: 8), 0.528, accuracy: 0.00001)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.8, multiplier: 8), 1)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0, multiplier: 32), 0)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.0030469215, multiplier: 32), 0.09750149, accuracy: 0.00001)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.066, multiplier: 16), 1)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.25, multiplier: 1), 0.25)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.8, multiplier: 0), 0)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0, multiplier: 48), 0)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0.0030469215, multiplier: 48), 0.14625223, accuracy: 0.00001)
        XCTAssertEqual(NativeStreamControllerRumbleGain.normalize(.infinity), 1)
        XCTAssertEqual(NativeStreamControllerRumbleGain.normalize(-1), 0)
        XCTAssertEqual(NativeStreamControllerRumbleGain.normalize(99), 64)
    }

    func testGameSirMotorCommandsPreserveFramingAndIndependentMotors() {
        XCTAssertEqual(Array(NativeStreamGameSirMotorPacket.packet(low: 0, high: 0)), [4, 0, 1, 0, 1, 0, 0, 0, 0])
        XCTAssertEqual(Array(NativeStreamGameSirMotorPacket.packet(low: 65535, high: 0)), [4, 255, 1, 0, 1, 0, 0, 0, 0])
        XCTAssertEqual(Array(NativeStreamGameSirMotorPacket.packet(low: 0, high: 65535)), [4, 0, 1, 255, 1, 0, 0, 0, 0])
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(512, gain: 48), 24576)
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(512, gain: 64), 32768)
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(65535, gain: 64), 65535)
        XCTAssertEqual(NativeStreamControllerRumbleGain.apply(0, multiplier: 64), 0)
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(512, gain: 0), 0)
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(65535, gain: 48), 65535)
        XCTAssertEqual(NativeStreamGameSirMotorPacket.amplitude(-1, gain: 48), 0)
    }

    func testGameSirAccessoryRoutingMatchesOnlyG8MFi() {
        XCTAssertTrue(NativeStreamGameSirMotorPacket.isTarget(vendorName: "GameSir-G8+ MFi"))
        XCTAssertTrue(NativeStreamGameSirMotorPacket.isTarget(vendorName: "gamesir g8+ mfi"))
        XCTAssertFalse(NativeStreamGameSirMotorPacket.isTarget(vendorName: "GameSir G8 Plus Bluetooth"))
        XCTAssertFalse(NativeStreamGameSirMotorPacket.isTarget(vendorName: "Xbox Wireless Controller"))
        XCTAssertFalse(NativeStreamGameSirMotorPacket.isTarget(vendorName: nil))
    }

    func testControllerRumblePercentLabelsMatchQuarterSteps() {
        for (gain, label) in [(0.0, "Off"), (16.0, "25%"), (32.0, "50%"), (48.0, "75%"), (64.0, "100%")] {
            XCTAssertEqual(NativeStreamControllerRumbleGain.label(gain), label)
        }
        XCTAssertEqual(NativeStreamControllerRumbleGain.label(32), "50%")
    }

    func testControllerRumbleGainMigratesAndPersistsWithoutChangingPhoneFallback() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertEqual(legacy.controllerRumbleStrength, 1)
        var settings = AppSettings.default
        settings.controllerRumbleStrength = 8
        settings.phoneRumbleFallback = false
        let restored = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(restored.controllerRumbleStrength, 8)
        XCTAssertFalse(restored.phoneRumbleFallback)
        settings.controllerRumbleStrength = 32
        let strongest = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(strongest.controllerRumbleStrength, 32)
        XCTAssertFalse(strongest.phoneRumbleFallback)
        for gain in [0.0, 48.0, 64.0] {
            settings.controllerRumbleStrength = gain
            let saved = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
            XCTAssertEqual(saved.controllerRumbleStrength, gain)
            XCTAssertFalse(saved.phoneRumbleFallback)
        }
    }

    func testLiveActivityProgressRemainsFiniteAndBoundedForRestoredState() {
        for progress: Double? in [nil, .nan, .infinity, -.infinity, -5, 0, 0.5, 1, 5, .greatestFiniteMagnitude] {
            for phase in [QueueActivityAttributes.ContentState.Phase.queued, .waiting, .ready] {
                let fraction = QueueActivityProgress.barFraction(progress, phase: phase)
                XCTAssertTrue(fraction.isFinite)
                XCTAssertTrue((0...1).contains(fraction))
            }
        }
        XCTAssertNil(QueueActivityProgress.normalized(.nan))
        XCTAssertNil(QueueActivityProgress.normalized(.infinity))
        XCTAssertEqual(QueueActivityProgress.normalized(-1), 0)
        XCTAssertEqual(QueueActivityProgress.normalized(2), 1)
        XCTAssertEqual(QueueActivityProgress.barFraction(0.5, phase: .queued), 0.5)
        XCTAssertEqual(QueueActivityProgress.barFraction(nil, phase: .waiting), 0)
        XCTAssertEqual(QueueActivityProgress.barFraction(nil, phase: .ready), 1)
    }

    func testStaleLiveActivitiesNeverOfferResumeOrOldQueueProgress() {
        for phase in [QueueActivityAttributes.ContentState.Phase.queued, .waiting, .ready] {
            let state = QueueActivityAttributes.ContentState(phase: phase, headline: "Ready to play",
                detail: "Tap to resume", queueLabel: "Q8", queuePosition: 8, progress: 0.6, waitStartedAt: .now)
            let presentation = QueueActivityPresentation(state: state, isStale: true)
            XCTAssertFalse(presentation.canResume)
            XCTAssertNil(presentation.queuePosition)
            XCTAssertNil(presentation.progress)
            XCTAssertEqual(presentation.phaseLabel, "Check session")
            XCTAssertEqual(presentation.destination(sessionId: "session")?.absoluteString, "opennow://")
            XCTAssertFalse(presentation.headline.contains("Ready"))
            XCTAssertNotEqual(presentation.symbol, "play.fill")
        }
    }

    func testLiveActivityKeepsUnknownProgressUnknownAndSuppressesSetupQueuePosition() {
        let ready = QueueActivityAttributes.ContentState(phase: .ready, headline: "Ready", detail: "Play",
                                                         queueLabel: "Ready", queuePosition: nil)
        XCTAssertTrue(QueueActivityPresentation(state: ready, isStale: false).canResume)
        for progress: Double? in [nil, .nan, .infinity, -.infinity] {
            let state = QueueActivityAttributes.ContentState(phase: .waiting, headline: "Setting up",
                detail: "Preparing", queueLabel: "Setup", queuePosition: 4, progress: progress)
            let presentation = QueueActivityPresentation(state: state, isStale: false)
            XCTAssertNil(presentation.progress)
            XCTAssertNil(presentation.queuePosition)
        }
        XCTAssertEqual(QueueActivityProgress.barFraction(0.25, phase: .waiting), 0.25)
        XCTAssertEqual(QueueActivityProgress.barFraction(0, phase: .queued), 0)
    }

    func testLiveActivityProgressTintUsesThemeFocusAndFallsBackToNocturne() throws {
        var state = QueueActivityAttributes.ContentState(phase: .queued, headline: "In queue", detail: "Queue #4",
                                                         queueLabel: "Q4", queuePosition: 4, progress: 0.5)
        XCTAssertEqual(QueueActivityPresentation(state: state, isStale: false).progressTintHex, 0x7FD4FF)

        // An activity started by an older build has no colour in its state.
        let legacy = #"{"phase":"queued","headline":"In queue","detail":"Queue #4","queueLabel":"Q4","queuePosition":4}"#
        let decoded = try JSONDecoder().decode(QueueActivityAttributes.ContentState.self, from: Data(legacy.utf8))
        XCTAssertNil(decoded.focusHex)
        XCTAssertEqual(QueueActivityPresentation(state: decoded, isStale: false).progressTintHex, 0x7FD4FF)

        var settings = AppSettings.default
        settings.themeAccentOverride = true
        settings.themeAccent = .violet
        state.focusHex = OpenNOWTheme(settings: settings).dark.focus.hex
        let roundTripped = try JSONDecoder().decode(QueueActivityAttributes.ContentState.self,
                                                    from: JSONEncoder().encode(state))
        XCTAssertEqual(QueueActivityPresentation(state: roundTripped, isStale: false).progressTintHex, 0xA78BFA)

        state.focusHex = 0x1_000_000
        XCTAssertEqual(QueueActivityPresentation(state: state, isStale: false).progressTintHex, 0x7FD4FF)
    }

    func testCloudSessionTerminalStatesMatchAndroidAndCleanupIsNotTerminal() throws {
        for status in [4, 5, 7, 8, 100] {
            XCTAssertTrue(SessionLifecyclePolicy.isTerminal(status))
            XCTAssertThrowsError(try SessionLifecyclePolicy.sessionObject(in: [
                "requestStatus": ["statusCode": 1], "session": ["status": status]
            ], httpStatus: 200)) { error in
                XCTAssertTrue(error is RemoteSessionEndedError)
            }
        }
        for status in [1, 2, 3, 6] {
            XCTAssertFalse(SessionLifecyclePolicy.isTerminal(status))
            let result = try SessionLifecyclePolicy.sessionObject(in: [
                "requestStatus": ["statusCode": "1"], "session": ["status": "\(status)"]
            ], httpStatus: 200)
            XCTAssertEqual(SessionConnectionPolicy.integer(result["status"]), status)
        }
        XCTAssertFalse(SessionLifecyclePolicy.isLaunchable(6))
    }

    func testIncompleteOrFailedSessionChecksAreNotEvidenceOfAReadyOrEndedSession() {
        for payload: [String: Any] in [[:], ["requestStatus": ["statusCode": 1]],
            ["requestStatus": ["statusCode": 1], "session": ["status": true]],
            ["requestStatus": ["statusCode": 1], "session": ["status": 0]],
            ["requestStatus": ["statusCode": 503], "session": ["status": 3]]] {
            XCTAssertThrowsError(try SessionLifecyclePolicy.sessionObject(in: payload, httpStatus: 200)) { error in
                XCTAssertFalse(SessionLifecyclePolicy.isEnded(error))
            }
        }
        for code in [401, 403, 429, 500, 503] {
            XCTAssertFalse(SessionLifecyclePolicy.isEnded(NSError(domain: "OpenNOW.Session", code: code)))
        }
        for code in [404, 410] {
            XCTAssertTrue(SessionLifecyclePolicy.isEnded(NSError(domain: "OpenNOW.Session", code: code)))
            XCTAssertFalse(SessionLifecyclePolicy.isEnded(NSError(domain: "OpenNOW.SessionList", code: code)))
        }
        XCTAssertFalse(SessionLifecyclePolicy.isEnded(URLError(.timedOut)))
        XCTAssertFalse(SessionLifecyclePolicy.isEnded(CancellationError()))
    }

    @MainActor
    func testEndedSessionClearsResumeSurfacesAndPersistedSnapshotsWithoutAReplacement() {
        let defaults = UserDefaults.standard
        let keys = ["OpenNOW.iOS.settings", "OpenNOW.iOS.activeSession", "OpenNOW.iOS.activeStreamSettings"]
        let saved = keys.map { defaults.data(forKey: $0) }
        defer {
            for (key, value) in zip(keys, saved) {
                if let value { defaults.set(value, forKey: key) }
                else { defaults.removeObject(forKey: key) }
            }
        }
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 8)
        store.streamSession = store.activeSession
        store.handleEndedSession(id: "different-session")
        XCTAssertNotNil(store.activeSession)
        store.handleEndedSession(id: "debug-queue-preview")
        XCTAssertNil(store.activeSession)
        XCTAssertNil(store.streamSession)
        XCTAssertNil(store.activeStreamSettings)
        XCTAssertFalse(store.showStreamLoading)
        XCTAssertFalse(store.queueOverlayVisible)
        XCTAssertFalse(store.canReopenStreamer)
        XCTAssertFalse(store.canJumpBackToSession)
        XCTAssertNil(defaults.data(forKey: "OpenNOW.iOS.activeSession"))
        XCTAssertNil(defaults.data(forKey: "OpenNOW.iOS.activeStreamSettings"))
    }

    func testSessionEndConfirmationIsPinnedToIdentityAndPhase() {
        var session = queueFixture()
        let queued = SessionEndTarget.current(session)
        XCTAssertEqual(queued.actionTitle, "Leave Queue")
        XCTAssertTrue(queued.message.contains("lose your place"))
        XCTAssertTrue(queued.matches(activeSession: session, remoteSessions: []))
        XCTAssertFalse(queued.matches(activeSession: nil, remoteSessions: []))
        session.status = 3
        XCTAssertFalse(queued.matches(activeSession: session, remoteSessions: []))
        let running = SessionEndTarget.current(session)
        XCTAssertEqual(running.actionTitle, "End Cloud Session")
        XCTAssertTrue(running.message.contains("unsaved progress"))
        let remote = RemoteSessionCandidate(id: "remote", appId: "1", status: 3, serverIp: nil,
                                             streamSettingsSignature: nil, resolution: nil, fps: nil)
        let remoteTarget = SessionEndTarget.remote(remote, title: "Game")
        XCTAssertTrue(remoteTarget.matches(activeSession: nil, remoteSessions: [remote]))
        XCTAssertFalse(remoteTarget.matches(activeSession: session, remoteSessions: []))
    }

    func testPrintedWasteEstimatesRejectInvalidValuesAndRemainBounded() {
        for invalid: Double? in [nil, -1, .nan, .infinity, -.infinity] {
            XCTAssertNil(PrintedWasteQueuePresentation.estimatedWait(etaMs: invalid))
        }
        XCTAssertEqual(PrintedWasteQueuePresentation.estimatedWait(etaMs: 0), "Under 1 min")
        XCTAssertEqual(PrintedWasteQueuePresentation.estimatedWait(etaMs: 59_999), "Under 1 min")
        XCTAssertEqual(PrintedWasteQueuePresentation.estimatedWait(etaMs: 60_000), "1 min")
        XCTAssertEqual(PrintedWasteQueuePresentation.estimatedWait(etaMs: 3_600_000), "1 hr")
        XCTAssertEqual(PrintedWasteQueuePresentation.estimatedWait(etaMs: .greatestFiniteMagnitude), "24+ hr")
    }

    func testServerPickerShowsLatencyOnlyWhenMeasured() {
        XCTAssertEqual(PrintedWasteQueuePresentation.pingLabel(pingMs: 23, isMeasuring: false), "23 ms")
        XCTAssertEqual(PrintedWasteQueuePresentation.pingLabel(pingMs: nil, isMeasuring: true), "Testing")
        // A reading from the previous probe is not shown while a new one runs.
        XCTAssertEqual(PrintedWasteQueuePresentation.pingLabel(pingMs: 23, isMeasuring: true), "Testing")
        XCTAssertEqual(PrintedWasteQueuePresentation.pingLabel(pingMs: nil, isMeasuring: false), "Latency unavailable")
    }

    @MainActor
    func testSessionReportRendersInBothAppearancesAndLargeText() async throws {
        XCTAssertEqual(SessionReportView.latencyAxisUnit, "ms")
        let store = OpenNOWStore()
        store.installDebugStorePreview()
        store.installDebugSessionReportPreview()
        let report = try XCTUnwrap(store.sessionReport)
        XCTAssertTrue(report.showsTrendChart, "The preview report should draw the latency chart")
        for (scheme, size) in [(ColorScheme.dark, DynamicTypeSize.large), (.light, .large), (.dark, .accessibility3)] {
            let host = UIHostingController(rootView: SessionReportView(report: report, onReportProblem: {}, onDismiss: { _ in })
                .environment(\.colorScheme, scheme)
                .environment(\.dynamicTypeSize, size)
                .openNowTheme(store.settings))
            host.view.frame = CGRect(x: 0, y: 0, width: 393, height: 852)
            host.view.layoutIfNeeded()
            let fitting = host.sizeThatFits(in: CGSize(width: 393, height: 852))
            XCTAssertLessThanOrEqual(fitting.width, 393.5, "\(scheme) \(size)")
        }
    }

    func testSessionScreenDoesNotAdvertiseUnverifiedReadyState() {
        var session = queueFixture()
        session.status = 3
        let checking = SessionScreenPresentation(session: session, availability: .checking, isStreaming: false)
        XCTAssertTrue(checking.isChecking)
        XCTAssertEqual(checking.actionTitle, "Checking Session…")
        XCTAssertFalse(checking.status.contains("Ready"))
        let unverified = SessionScreenPresentation(session: session, availability: .unverified, isStreaming: false)
        XCTAssertEqual(unverified.actionTitle, "Check Session")
        XCTAssertFalse(unverified.status.contains("Ready"))
        let confirmed = SessionScreenPresentation(session: session, availability: .available, isStreaming: false)
        XCTAssertEqual(confirmed.actionTitle, "Resume Session")
        XCTAssertEqual(confirmed.status, "Ready to return")
    }

    @MainActor
    func testQueuePresentationDismissesFocusedCatalogInput() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let window = UIWindow(windowScene: scene)
        let input = UITextField(frame: CGRect(x: 20, y: 100, width: 200, height: 44))
        defer {
            input.resignFirstResponder()
            window.isHidden = true
            window.rootViewController = nil
            previousKeyWindow?.makeKeyAndVisible()
        }
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 24)
        store.minimizeQueueOverlay()
        let controller = UIHostingController(rootView: MainTabView(initialPage: .store)
            .environmentObject(store).openNowTheme(store.settings))
        window.rootViewController = controller
        window.makeKeyAndVisible()
        try await Task.sleep(nanoseconds: 300_000_000)
        controller.view.addSubview(input)
        XCTAssertTrue(input.becomeFirstResponder())
        XCTAssertTrue(input.isFirstResponder)

        store.maximizeQueueOverlay()
        try await Task.sleep(nanoseconds: 300_000_000)

        XCTAssertTrue(store.queueOverlayVisible)
        XCTAssertFalse(input.isFirstResponder)
        XCTAssertEqual(store.activeSession?.id, "debug-queue-preview")
    }

    @MainActor
    func testRestoringTheSessionSurfaceKeepsARunningStream() throws {
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 1, isSettingUp: true)
        store.streamSession = store.activeSession

        store.jumpBackToSession()

        XCTAssertEqual(try XCTUnwrap(store.streamSession).id, "debug-queue-preview")
    }

    @MainActor
    func testQueueSettingsAndLiveActivityPresentationsRender() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let window = UIWindow(windowScene: scene)
        defer {
            window.isHidden = true
            window.rootViewController = nil
            previousKeyWindow?.makeKeyAndVisible()
        }
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 24)

        func capture<V: View>(_ name: String, _ view: V) async throws {
            window.rootViewController = UIHostingController(rootView: view)
            window.makeKeyAndVisible()
            try await Task.sleep(nanoseconds: 300_000_000)
            window.layoutIfNeeded()
            let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
                window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
            }
            XCTAssertNotNil(image.cgImage)
            let attachment = XCTAttachment(image: image)
            attachment.name = "Parity-\(name)"
            attachment.lifetime = .keepAlways
            add(attachment)
        }

        try await capture("Queue", StreamLoadingView(coversBottomBar: true).environmentObject(store)
            .openNowTheme(store.settings))
        try await capture("Queue-Large-Text", StreamLoadingView(coversBottomBar: true).environmentObject(store)
            .environment(\.dynamicTypeSize, .accessibility2)
            .openNowTheme(store.settings))
        store.installDebugQueuePreview(position: 24, isSettingUp: true)
        try await capture("Queue-Setup", StreamLoadingView(coversBottomBar: true).environmentObject(store)
            .openNowTheme(store.settings))
        store.installDebugQueuePreview(position: 1)
        try await capture("Queue-Next", StreamLoadingView(coversBottomBar: true).environmentObject(store)
            .openNowTheme(store.settings))
        store.installDebugQueuePreview(position: 24)
        let game = try XCTUnwrap(store.activeSession?.game)
        try await capture("Server-Selector", PrintedWasteQueueView(game: game, onConfirm: { _ in }, usesPreviewServers: true)
            .environmentObject(store).openNowTheme(store.settings))
        try await capture("Server-Selector-Large-Text", PrintedWasteQueueView(game: game, onConfirm: { _ in }, usesPreviewServers: true)
            .environmentObject(store).environment(\.dynamicTypeSize, .accessibility2)
            .openNowTheme(store.settings))
        try await capture("Settings", SettingsView().environmentObject(store).openNowTheme(store.settings))
        store.installDebugLibraryPreview()
        try await capture("Library", LibraryView().environmentObject(store)
            .environmentObject(CatalogControllerShortcutCoordinator()).openNowTheme(store.settings))
        try await capture("Library-Large-Text", LibraryView().environmentObject(store)
            .environmentObject(CatalogControllerShortcutCoordinator())
            .environment(\.dynamicTypeSize, .accessibility2).openNowTheme(store.settings))
        // Queued-Rose carries a theme focus colour, which tints the progress ring and bar.
        for (name, phase, stale, focusHex) in [
            ("Queued", QueueActivityAttributes.ContentState.Phase.queued, false, UInt32?.none),
            ("Queued-Rose", .queued, false, 0xFF8A9A),
            ("Setup", .waiting, false, nil), ("Ready", .ready, false, nil), ("Stale", .ready, true, nil)
        ] {
            let state = QueueActivityAttributes.ContentState(phase: phase,
                headline: phase == .ready ? "Ready to play" : phase == .waiting ? "Preparing your rig" : "In queue",
                detail: phase == .ready ? "Your cloud rig is ready" : "Waiting for a cloud rig",
                queueLabel: "Queue", queuePosition: phase == .queued ? 24 : nil,
                progress: phase == .queued ? 0.4 : nil, focusHex: focusHex)
            let card = LockScreenQueueLiveActivityView(
                attributes: QueueActivityAttributes(sessionId: "snapshot", gameTitle: "Cyberpunk 2077", storeName: "Steam"),
                presentation: QueueActivityPresentation(state: state, isStale: stale))
                .clipShape(RoundedRectangle(cornerRadius: 24))
                .padding(16)
                .frame(maxHeight: .infinity, alignment: .center)
                .background(Color.gray.opacity(0.2))
            try await capture("LiveActivity-\(name)", card)
        }
    }

    func testQueueTrendsWithdrawStaleEstimatesAndIgnoreOutOfOrderSamples() {
        let start = Date(timeIntervalSinceReferenceDate: 100)
        var trend = QueueTrendEstimator()
        trend.record(position: 30, at: start)
        trend.record(position: 24, at: start.addingTimeInterval(30))
        trend.record(position: 18, at: start.addingTimeInterval(60))
        XCTAssertNotNil(trend.estimate(now: start.addingTimeInterval(60)))
        trend.record(position: 99, at: start.addingTimeInterval(30))
        XCTAssertEqual(trend.samples.count, 3)
        XCTAssertNil(trend.estimate(now: start.addingTimeInterval(151)))
        trend.record(position: 22, at: start.addingTimeInterval(90))
        XCTAssertEqual(trend.trend(now: start.addingTimeInterval(90)), .slipped)
        XCTAssertEqual(QueueTrendEstimator.Estimate(lowMinutes: 61, highMinutes: 61).label, "over an hour left")
    }

    func testMetal4RenderingIsOptInAndPersistsIndependentlyOfHDRAndMetalFX() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertFalse(legacy.metal4Enabled)
        var settings = AppSettings.default
        XCTAssertFalse(settings.metal4Enabled)
        settings.hdrEnabled = true
        settings.metalFXUpscalingEnabled = true
        for enabled in [true, false] {
            settings.metal4Enabled = enabled
            let restored = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
            XCTAssertEqual(restored.metal4Enabled, enabled)
            XCTAssertTrue(restored.hdrEnabled)
            XCTAssertTrue(restored.metalFXUpscalingEnabled)
        }
    }

    func testRetiredFrameGenerationPreferencesAreIgnoredAndOmittedOnSave() throws {
        var settings = AppSettings.default
        settings.preferredResolution = "2560x1440"
        settings.preferredFPS = 120
        settings.preferredCodec = "AV1"
        settings.hdrEnabled = true
        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        settings.metalFXUpscalingEnabled = true
        settings.metalFXQualityPreset = .quality
        let encoded = try JSONEncoder().encode(settings)
        // Compare with the ordinary load path, which also normalizes unrelated
        // legacy defaults such as the automatic region and report version.
        let baseline = try JSONDecoder().decode(AppSettings.self, from: encoded)
        var legacy = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        legacy["frameGenerationEnabled"] = true
        legacy["frameGenerationQuality"] = "native"
        legacy["showMetalPerformanceHUD"] = true
        let restored = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: legacy))
        XCTAssertEqual(restored, baseline)
        XCTAssertEqual(restored.preferredResolution, "2560x1440")
        XCTAssertEqual(restored.preferredFPS, 120)
        XCTAssertEqual(restored.preferredCodec, "AV1")
        XCTAssertTrue(restored.hdrEnabled)
        XCTAssertEqual(restored.preferredColorQuality, StreamColorQuality.tenBit420.rawValue)
        XCTAssertTrue(restored.metalFXUpscalingEnabled)
        XCTAssertEqual(restored.metalFXQualityPreset, .quality)
        let saved = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(restored)) as? [String: Any])
        XCTAssertNil(saved["frameGenerationEnabled"])
        XCTAssertNil(saved["frameGenerationQuality"])
        XCTAssertNil(saved["showMetalPerformanceHUD"])
        let display = CGSize(width: 2868, height: 1320)
        let resolution = try XCTUnwrap(StreamSettingsResolver.metalFXResolution(preset: .quality,
            aspectRatio: "21:9", displaySize: display, stretch: true, membershipTier: "ULTIMATE"))
        XCTAssertEqual(resolution.value, "2560x1080")
    }

    func testNativeEffectsColorMetadataPreservesHDRAndRejectsAmbiguity() throws {
        func buffer(_ format:OSType) throws -> CVPixelBuffer {
            var result:CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil,64,32,format,
                [kCVPixelBufferIOSurfacePropertiesKey:[:],kCVPixelBufferMetalCompatibilityKey:true] as CFDictionary,&result),kCVReturnSuccess)
            return try XCTUnwrap(result)
        }
        let yuv = try buffer(kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange)
        XCTAssertEqual(NativeStreamMetalVideoInput.color(yuv)?.presentationTransfer,0)
        CVBufferSetAttachment(yuv,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,.shouldPropagate)
        XCTAssertNil(NativeStreamMetalVideoInput.color(yuv))
        CVBufferSetAttachment(yuv,kCVImageBufferColorPrimariesKey,kCVImageBufferColorPrimaries_ITU_R_2020,.shouldPropagate)
        XCTAssertEqual(NativeStreamMetalVideoInput.color(yuv)?.presentationTransfer,1)
        CVBufferSetAttachment(yuv,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_ITU_R_2100_HLG,.shouldPropagate)
        XCTAssertEqual(NativeStreamMetalVideoInput.color(yuv)?.transfer,2)
        CVBufferSetAttachment(yuv,kCVImageBufferTransferFunctionKey,"UnknownTransfer" as CFString,.shouldPropagate)
        XCTAssertNil(NativeStreamMetalVideoInput.color(yuv))
        let half = try buffer(kCVPixelFormatType_64RGBAHalf)
        XCTAssertNil(NativeStreamMetalVideoInput.color(half))
        CVBufferSetAttachment(half,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_Linear,.shouldPropagate)
        CVBufferSetAttachment(half,kCVImageBufferCGColorSpaceKey,NativeStreamVideoEffectsPolicy.workingColorSpace(hdr:true),.shouldPropagate)
        XCTAssertEqual(NativeStreamMetalVideoInput.color(half)?.presentationTransfer,1)
        CVBufferSetAttachment(half,kCVImageBufferColorPrimariesKey,kCVImageBufferColorPrimaries_ITU_R_709_2,.shouldPropagate)
        XCTAssertNil(NativeStreamMetalVideoInput.color(half))
        CVBufferRemoveAttachment(half,kCVImageBufferColorPrimariesKey)
        CVBufferSetAttachment(half,kCVImageBufferCGColorSpaceKey,CGColorSpace(name:CGColorSpace.displayP3)!, .shouldPropagate)
        XCTAssertNil(NativeStreamMetalVideoInput.color(half))
    }

    func testSelectingEightBitDisablesHDRAndSurvivesSettingsReloadAndLaunch() throws {
        var initial = AppSettings.default
        initial.experimentalNativeNVSTEnabled = true
        initial.preferredCodec = "H265"
        initial.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        initial.hdrEnabled = true
        initial.metalFXUpscalingEnabled = true
        let selected = StreamSettingsResolver.selectingColor(.eightBit420,in:initial)
        let restored = try JSONDecoder().decode(AppSettings.self,from:JSONEncoder().encode(selected))
        let launch = NativeStreamLaunchSettingsResolver.resolve(restored).settings
        XCTAssertFalse(launch.hdrEnabled)
        XCTAssertEqual(launch.preferredColorQuality,StreamColorQuality.eightBit420.rawValue)
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for:launch),.eightBit420)
        XCTAssertFalse(StreamSettingsResolver.requiresDesktopColorProvisioning(for:launch))
        XCTAssertTrue(launch.metalFXUpscalingEnabled)
        XCTAssertEqual(launch.preferredCodec,"H265")
        let quality = StreamSettingsResolver.colorQuality(for:launch)
        let request = CloudMatchStreamingFeatureRequest.build(settings:launch,
            profile:StreamSettingsResolver.profile(for:launch),bitDepth:quality.bitDepth,chromaFormat:quality.chromaFormat)
        XCTAssertEqual(request["trueHdr"] as? Bool,false)
        XCTAssertEqual(request["bitDepth"] as? Int,0)
        XCTAssertEqual(request["chromaFormat"] as? Int,0)
        XCTAssertFalse(StreamSettingsResolver.remoteColorMatches(color:.tenBit444,hdr:true,settings:launch))
        XCTAssertTrue(StreamSettingsResolver.remoteColorMatches(color:.eightBit420,hdr:false,settings:launch))
        XCTAssertNotEqual(StreamSettingsResolver.sessionSignature(for:initial),StreamSettingsResolver.sessionSignature(for:launch))
        let sdp = NativeStreamSDP.buildNvstSDP(offerSDP:"",localAnswerSDP:"",
            profile:StreamSettingsResolver.profile(for:launch),settings:launch,codec:.h265)
        XCTAssertTrue(sdp.contains("a=video.dynamicRangeMode:0\n"))
        XCTAssertTrue(sdp.contains("a=video.bitDepth:8\n"))
    }

    func testHDRTogglePreservesExplicitSDRChromaAndReenablesTenBit() throws {
        var initial = AppSettings.default
        initial.experimentalNativeNVSTEnabled = true
        initial.preferredCodec = "H265"
        initial.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        initial.hdrEnabled = true
        let off = StreamSettingsResolver.selectingHDR(false,in:initial,h265Available:true)
        let reloaded = try JSONDecoder().decode(AppSettings.self,from:JSONEncoder().encode(off))
        XCTAssertFalse(reloaded.hdrEnabled)
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for:reloaded),.tenBit444)
        let chromaOff = StreamSettingsResolver.selectingColor(.tenBit420,in:reloaded)
        XCTAssertFalse(chromaOff.hdrEnabled)
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for:chromaOff),.tenBit420)
        let eightBit = StreamSettingsResolver.selectingColor(.eightBit420,in:chromaOff)
        let on = StreamSettingsResolver.selectingHDR(true,in:eightBit,h265Available:true)
        XCTAssertTrue(on.hdrEnabled)
        XCTAssertEqual(on.preferredColorQuality,StreamColorQuality.tenBit420.rawValue)
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for:on),.tenBit420)
        XCTAssertFalse(StreamSettingsResolver.requiresDesktopColorProvisioning(for:on))
        XCTAssertEqual(StreamSettingsResolver.selectingColor(.tenBit420,in:initial).hdrEnabled,true)
    }

    func testVideoSelectionKeepsCodecRulesAndLegacyHDRMigration() {
        var initial = AppSettings.default
        initial.preferredCodec = "AV1"
        initial.experimentalNativeNVSTEnabled = true
        let fullChroma = StreamSettingsResolver.selectingColor(.tenBit444,in:initial)
        XCTAssertEqual(fullChroma.preferredCodec,"H265")
        XCTAssertFalse(fullChroma.hdrEnabled)
        let hdr = StreamSettingsResolver.selectingHDR(true,in:initial,h265Available:false)
        XCTAssertEqual(hdr.preferredCodec,"AV1")
        XCTAssertEqual(hdr.preferredColorQuality,StreamColorQuality.tenBit420.rawValue)
        // Old saved HDR + 8-bit settings retain their migration behavior. Only
        // a new explicit 8-bit picker choice turns HDR off.
        initial.hdrEnabled = true
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for:initial),.tenBit420)
        XCTAssertFalse(StreamSettingsResolver.selectingColor(.eightBit420,in:initial).hdrEnabled)
    }

    func testDisplayClockRunsAtThePanelRateAndNeverBelowTheStreamRate() {
        for (streamFPS, displayFPS, minimum, maximum) in [
            (60, 60, 60, 60), (60, 120, 60, 120), (120, 120, 120, 120), (240, 120, 120, 120),
            (120, 60, 60, 60), (30, 120, 30, 120), (60, 30, 30, 30), (0, 60, 1, 60), (60, 0, 1, 1)
        ] {
            let range = nativeStreamDisplayFrameRateRange(streamFPS: streamFPS, displayMaximumFPS: displayFPS)
            XCTAssertEqual(range.minimum, Float(minimum))
            XCTAssertEqual(range.maximum, Float(maximum))
            // A 60 fps stream on a 120 Hz panel is presented on the 120 Hz grid.
            XCTAssertEqual(range.preferred, Float(maximum))
        }
    }

    func testPresentationRatesCountActualDisplayedFramesAndExpire() throws {
        var meter = NativeStreamPresentationRateMeter()
        XCTAssertNil(meter.snapshot(now: 100))
        for i in 0...240 { meter.observe(time: 100 + Double(i)/120) }
        let rates = try XCTUnwrap(meter.snapshot(now: 102))
        XCTAssertEqual(rates.displayedFPS, 120, accuracy: 0.01)
        meter.observe(time: 101) // delayed/out-of-order callback
        meter.observe(time: .nan)
        XCTAssertEqual(meter.snapshot(now: 102), rates)
        XCTAssertNil(meter.snapshot(now: 99))
        XCTAssertNil(meter.snapshot(now: 105))
        meter.observe(time: 110) // resume starts a fresh window
        XCTAssertNil(meter.snapshot(now: 110))
        for i in 1...60 { meter.observe(time: 110 + Double(i)/60) }
        let realOnly = try XCTUnwrap(meter.snapshot(now: 111))
        XCTAssertEqual(realOnly.displayedFPS, 60, accuracy: 0.01)
    }

    func testMetalFXPresetsSelectEligibleSizesAndRespectPlanAndAspect() throws {
        let phone = CGSize(width: 2796, height: 1290)
        let selected = try [MetalFXQualityPreset.quality, .balanced, .performance].map { preset in
            try XCTUnwrap(StreamSettingsResolver.metalFXResolution(preset: preset, aspectRatio: "16:10",
                displaySize: phone, stretch: false, membershipTier: "ULTIMATE"))
        }
        XCTAssertEqual(selected.map(\.value), ["1680x1050", "1440x900", "1280x800"])
        for choice in selected {
            let source = StreamSettingsResolver.pixelSize(choice.value)
            let output = NativeStreamVideoEffectsPolicy.presentationSize(source: source, display: phone, stretch: false)
            XCTAssertNotNil(NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: output))
            XCTAssertEqual(output.width / output.height, 1.6, accuracy: 0.001)
        }
        XCTAssertNil(StreamSettingsResolver.metalFXResolution(preset: .manual, aspectRatio: "16:10",
            displaySize: phone, stretch: false, membershipTier: "ULTIMATE"))
        XCTAssertNil(StreamSettingsResolver.metalFXResolution(preset: .quality, aspectRatio: "32:9",
            displaySize: phone, stretch: false, membershipTier: "ULTIMATE"))
        let hugeDisplay = CGSize(width: 7680, height: 4320)
        let free = try XCTUnwrap(StreamSettingsResolver.metalFXResolution(preset: .quality, aspectRatio: "16:9",
            displaySize: hugeDisplay, stretch: false, membershipTier: nil))
        XCTAssertEqual(free.value, "1920x1080")
        XCTAssertEqual(free.requiredPlan, .free)
        let filled = NativeStreamVideoEffectsPolicy.presentationSize(source: CGSize(width: 1280, height: 800),
            display: phone, stretch: true)
        XCTAssertEqual(filled, phone)
    }

    func testMetalFXEligibilityUsesFittedOutputGeometry() {
        // A 16:10 source fitted within the narrower-height landscape phone viewport
        // must not be advertised as upscaling when both axes actually shrink.
        XCTAssertNil(NativeStreamVideoEffectsPolicy.upscaleSize(source: CGSize(width: 2560, height: 1600),
            destination: CGSize(width: 2064, height: 1290)))
        XCTAssertEqual(NativeStreamVideoEffectsPolicy.upscaleSize(source: CGSize(width: 1920, height: 1200),
            destination: CGSize(width: 2064, height: 1290)), CGSize(width: 2064, height: 1290))
        XCTAssertEqual(NativeStreamVideoEffectsPolicy.upscaleSize(source: CGSize(width: 2560, height: 1080),
            destination: CGSize(width: 2868, height: 1320)), CGSize(width: 2868, height: 1320))
        XCTAssertEqual(NativeStreamVideoEffectsPolicy.upscaleSize(source: CGSize(width: 1920, height: 1080),
            destination: CGSize(width: 2560, height: 1440)), CGSize(width: 2560, height: 1440))
    }

    func testMetalFXEnabledButIneligibleUsesSinglePassHDRRenderer() {
        let source = CGSize(width: 2560, height: 1080)
        for destination in [source, CGSize(width: 2580, height: 1088),
                            CGSize(width: 1920, height: 810), CGSize(width: 11000, height: 4640)] {
            let eligible = NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: destination) != nil
            XCTAssertFalse(eligible)
            XCTAssertTrue(NativeStreamVideoEffectsPolicy.canUseDirectHDRPath(
                upscalingEnabled: true, upscaleEligible: eligible, sharpeningAmount: 0))
            XCTAssertFalse(NativeStreamVideoEffectsPolicy.canUseDirectHDRPath(
                upscalingEnabled: true, upscaleEligible: eligible, sharpeningAmount: 0.1))
        }
    }

    func testMetalFXQualityUpscalesNearNativeResolutionToDisplay() throws {
        let display = CGSize(width: 2868, height: 1320)
        for stretch in [false, true] {
            let resolution = try XCTUnwrap(StreamSettingsResolver.metalFXResolution(preset: .quality,
                aspectRatio: "21:9", displaySize: display, stretch: stretch, membershipTier: "ULTIMATE"))
            XCTAssertEqual(resolution.value, "2560x1080")
            let source = StreamSettingsResolver.pixelSize(resolution.value)
            let target = NativeStreamVideoEffectsPolicy.presentationSize(
                source: source, display: display, stretch: stretch)
            let output = try XCTUnwrap(NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: target))
            XCTAssertEqual(output, CGSize(width: 2868, height: stretch ? 1320 : 1210))
            if !stretch {
                XCTAssertEqual(target.width / target.height, source.width / source.height, accuracy: 0.0001)
            }
            XCTAssertFalse(NativeStreamVideoEffectsPolicy.canUseDirectHDRPath(
                upscalingEnabled: true, upscaleEligible: true, sharpeningAmount: 0))
            XCTAssertTrue(NativeStreamVideoEffectsPolicy.canUseDirectHDRPath(
                upscalingEnabled: false, upscaleEligible: true, sharpeningAmount: 0))
        }
    }

    func testMetal4FrameSlotPolicyMatchesTripleBufferedRenderers() {
        XCTAssertEqual(NativeStreamMetal4FrameSlotPolicy.inFlightCount, 3)
        XCTAssertEqual(NativeStreamMetal4FrameSlotPolicy.indices, [0, 1, 2])
        XCTAssertTrue(NativeStreamMetal4FrameSlotPolicy.isComplete(3))
        XCTAssertFalse(NativeStreamMetal4FrameSlotPolicy.isComplete(2))
    }

    func testGPUQueueDependencyWaitsOnlyWhenRendererQueueChanges() {
        XCTAssertFalse(NativeStreamSubmissionQueue.metal4HDR.requiresWait(from: .metal4HDR))
        XCTAssertFalse(NativeStreamSubmissionQueue.metal3.requiresWait(from: .metal3))
        XCTAssertTrue(NativeStreamSubmissionQueue.metal4HDR.requiresWait(from: .metal3))
        XCTAssertTrue(NativeStreamSubmissionQueue.metal3.requiresWait(from: .metal4HDR))
        XCTAssertTrue(NativeStreamSubmissionQueue.metal4Effects.requiresWait(from: .metal4HDR))
        XCTAssertTrue(NativeStreamSubmissionQueue.metal4HDR.requiresWait(from: nil))
    }

    func testVideoEffectsSettingsMigrateOffAndRoundTripWithoutChangingStream() throws {
        let old = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertFalse(old.metalFXUpscalingEnabled)
        XCTAssertEqual(old.metalFXQualityPreset, .manual)
        var settings = AppSettings.default
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.hdrEnabled = true
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredCodec = "H265"
        settings.normalizeStreamDefaults()
        settings.metalFXUpscalingEnabled = true
        settings.metalFXQualityPreset = .balanced
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded, settings)
        XCTAssertEqual(decoded.preferredColorQuality, StreamColorQuality.tenBit444.rawValue)
        XCTAssertTrue(decoded.hdrEnabled)
    }

    func testVideoEffectsAvoidDownscaling() {
        let source = CGSize(width: 1920, height: 1080)
        XCTAssertEqual(NativeStreamVideoEffectsPolicy.upscaleSize(source: source,
            destination: CGSize(width: 2560, height: 1440)), CGSize(width: 2560, height: 1440))
        XCTAssertNil(NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: source))
        XCTAssertNil(NativeStreamVideoEffectsPolicy.upscaleSize(source: source,
            destination: CGSize(width: 1280, height: 720)))

    }

    @MainActor
    func testMetalFXSpatialHDRRetainsHighlightsAndImageOrientation() async throws {
        #if canImport(MetalFX)
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        guard MTLFXSpatialScalerDescriptor.supportsDevice(device) else { throw XCTSkip("MetalFX unavailable on this simulator GPU") }
        let queue = try XCTUnwrap(device.makeCommandQueue())
        let context = CIContext(mtlDevice: device, options: [.cacheIntermediates: false])
        let scaler = NativeStreamSpatialUpscaler(device: device)
        let space = NativeStreamVideoEffectsPolicy.workingColorSpace(hdr: true)
        var data = [Float](repeating: 0, count: 64 * 32 * 4)
        for y in 0..<32 { for x in 0..<64 {
            let i = (y * 64 + x) * 4
            data[i] = x < 32 ? 4 : 0.1
            data[i + 1] = y < 16 ? 0.1 : 2
            data[i + 2] = 0.25; data[i + 3] = 1
        } }
        let image = data.withUnsafeBytes { CIImage(bitmapData: Data($0), bytesPerRow: 64 * 16,
            size: CGSize(width: 64, height: 32), format: .RGBAf, colorSpace: space) }
        var result: CIImage?
        for _ in 0..<200 {
            let command = try XCTUnwrap(queue.makeCommandBuffer())
            result = scaler.encode(image: image, sourceSize: image.extent.size,
                destinationSize: CGSize(width: 128, height: 64), hdr: true, context: context, commandBuffer: command)
            command.commit(); command.waitUntilCompleted()
            XCTAssertEqual(command.status, .completed)
            if result != nil { break }
            try await Task.sleep(nanoseconds: 10_000_000)
        }
        let output = try XCTUnwrap(result, scaler.status)
        XCTAssertEqual(output.extent.size, CGSize(width: 128, height: 64))
        let td = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .rgba32Float, width: 128, height: 64, mipmapped: false)
        td.storageMode = .shared; td.usage = [.renderTarget, .shaderRead, .shaderWrite]
        let texture = try XCTUnwrap(device.makeTexture(descriptor: td))
        let command = try XCTUnwrap(queue.makeCommandBuffer())
        context.render(output, to: texture, commandBuffer: command, bounds: output.extent, colorSpace: space)
        command.commit(); command.waitUntilCompleted()
        XCTAssertEqual(command.status, .completed)
        var values = [Float](repeating: 0, count: 128 * 64 * 4)
        values.withUnsafeMutableBytes { texture.getBytes($0.baseAddress!, bytesPerRow: 128 * 16,
            from: MTLRegionMake2D(0, 0, 128, 64), mipmapLevel: 0) }
        XCTAssertGreaterThan(values[(8 * 128 + 8) * 4], 3, "HDR highlights must not clamp to SDR")
        XCTAssertLessThan(values[(8 * 128 + 120) * 4], 0.5, "Horizontal orientation must be preserved")
        let reference = try XCTUnwrap(device.makeTexture(descriptor: td))
        let referenceCommand = try XCTUnwrap(queue.makeCommandBuffer())
        context.render(image.transformed(by: CGAffineTransform(scaleX: 2, y: 2)), to: reference,
            commandBuffer: referenceCommand, bounds: output.extent, colorSpace: space)
        referenceCommand.commit(); referenceCommand.waitUntilCompleted()
        XCTAssertEqual(referenceCommand.status, .completed)
        var baseline = [Float](repeating: 0, count: values.count)
        baseline.withUnsafeMutableBytes { reference.getBytes($0.baseAddress!, bytesPerRow: 128 * 16,
            from: MTLRegionMake2D(0, 0, 128, 64), mipmapLevel: 0) }
        for offset in [(8 * 128 + 8) * 4 + 1, (56 * 128 + 8) * 4 + 1] {
            XCTAssertEqual(values[offset], baseline[offset], accuracy: 0.1,
                "MetalFX must preserve ordinary playback orientation")
        }
        #else
        throw XCTSkip("Apple does not ship MetalFX in the iOS simulator SDK; device path is tested separately on macOS Metal")
        #endif
    }

    func testNativeKeyframeRecoverySendsExplicitControlCommandWithoutFeedbackChannel() throws {
        var sent: NvstControlCommand?
        var udpRequests = 0
        XCTAssertTrue(NativeStreamKeyframeRecovery.request(sendControl: { sent = $0; return true },
            sendUDP: { udpRequests += 1 }))
        XCTAssertEqual(try XCTUnwrap(sent).encoded, Data([0x02, 0x03, 0x02, 0x00, 0x00, 0x00]))
        XCTAssertEqual(udpRequests, 0)
    }

    func testNativeKeyframeRecoveryFallsBackWhenControlCannotSend() {
        var attempts = 0
        var udpRequests = 0
        XCTAssertFalse(NativeStreamKeyframeRecovery.request(sendControl: { _ in attempts += 1; return false },
            sendUDP: { udpRequests += 1 }))
        XCTAssertEqual(attempts, 1)
        XCTAssertEqual(udpRequests, 1)
    }

    func testDecodeInboxPreservesHealthyBurstsAndFIFO() {
        var inbox = NvstDecodeFrameInbox<Int>()
        for frame in 0..<12 {
            let events = inbox.offer(frame, isKeyframe: frame == 0, now: 1)
            XCTAssertEqual(events.discarded, 0)
            XCTAssertFalse(events.requestKeyframe)
        }
        for frame in 0..<12 {
            let next = inbox.take(now: 80_000_000)
            XCTAssertEqual(next.entry?.value, frame)
            XCTAssertFalse(next.events.resynchronised)
        }
        XCTAssertNil(inbox.take(now: 80_000_000).entry)
    }

    func testDecodeInboxOverflowDropsBrokenChainUntilFreshKeyframe() {
        var inbox = NvstDecodeFrameInbox<Int>(capacity: 4)
        for frame in 0..<4 { _ = inbox.offer(frame, isKeyframe: frame == 0, now: 1) }
        let overflow = inbox.offer(4, isKeyframe: false, now: 2)
        XCTAssertEqual(overflow.discarded, 5)
        XCTAssertTrue(overflow.resynchronised)
        XCTAssertTrue(overflow.requestKeyframe)
        XCTAssertTrue(inbox.awaitingKeyframe)
        XCTAssertEqual(inbox.count, 0)
        for frame in 5..<10_000 {
            let rejected = inbox.offer(frame, isKeyframe: false, now: 3)
            XCTAssertEqual(rejected.discarded, 1)
            XCTAssertFalse(rejected.requestKeyframe)
            XCTAssertEqual(inbox.count, 0)
        }
        XCTAssertTrue(inbox.offer(10_000, isKeyframe: false, now: 400_000_002).requestKeyframe)
        XCTAssertFalse(inbox.offer(10_001, isKeyframe: true, now: 400_000_003).requestKeyframe)
        _ = inbox.offer(10_002, isKeyframe: false, now: 400_000_004)
        XCTAssertEqual(inbox.take(now: 400_000_005).entry?.value, 10_001)
        XCTAssertEqual(inbox.take(now: 400_000_005).entry?.value, 10_002)
        XCTAssertFalse(inbox.awaitingKeyframe)
    }

    func testDecodeInboxExpiresQueuedWorkAndKeepsFreshRecoveryKeyframe() {
        var inbox = NvstDecodeFrameInbox<Int>(capacity: 2)
        _ = inbox.offer(0, isKeyframe: true, now: 0)
        _ = inbox.offer(1, isKeyframe: false, now: 1)
        let expired = inbox.take(now: 250_000_002)
        XCTAssertNil(expired.entry)
        XCTAssertEqual(expired.events.discarded, 2)
        XCTAssertTrue(expired.events.requestKeyframe)
        _ = inbox.offer(2, isKeyframe: true, now: 250_000_003)
        _ = inbox.offer(3, isKeyframe: false, now: 250_000_004)
        let recovery = inbox.offer(4, isKeyframe: true, now: 250_000_005)
        XCTAssertEqual(recovery.discarded, 2)
        XCTAssertFalse(recovery.requestKeyframe)
        XCTAssertEqual(inbox.take(now: 250_000_006).entry?.value, 4)
        inbox.removeAll()
        XCTAssertEqual(inbox.count, 0)
        XCTAssertFalse(inbox.awaitingKeyframe)
    }

    @available(iOS 17.0, *)
    func test444DecoderOffersCompatibleRangesWithoutAllowingDepthOrChromaDowngrade() {
        var format = NvstVideoToolboxDecoder.BitstreamFormat()
        format.bitDepth = 10; format.chroma = .yuv444
        for fullRange in [false, true] {
            let requests = NvstVideoToolboxDecoder.outputPixelFormatRequests(for: format,
                requiresTenBit444: true, sourceIsFullRange: fullRange)
            XCTAssertEqual(requests.count, 3)
            XCTAssertEqual(Set(requests[0]), Set([kCVPixelFormatType_444YpCbCr10BiPlanarFullRange,
                kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange]))
            XCTAssertEqual(requests[1], [fullRange ? kCVPixelFormatType_444YpCbCr10BiPlanarFullRange
                : kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange])
            for request in requests {
                XCTAssertTrue(request.allSatisfy { NativeStreamTenBitSurface.chroma($0) == "4:4:4" })
            }
        }
        format.chroma = .yuv420
        XCTAssertEqual(NvstVideoToolboxDecoder.outputPixelFormatRequests(for: format,
            requiresTenBit444: false, sourceIsFullRange: false),
            [[kCVPixelFormatType_420YpCbCr10BiPlanarFullRange]])
    }

    func testPresentationTrackerKeepsRatesDuringConcurrentSnapshots() throws {
        let tracker = NativeStreamPresentationTracker()
        let group = DispatchGroup()
        group.enter()
        DispatchQueue.global().async {
            for i in 0...240 { tracker.recordPresentation(at: 100 + Double(i) / 120) }
            group.leave()
        }
        group.enter()
        DispatchQueue.global().async {
            for _ in 0..<1000 { _ = tracker.rates(now: 102) }
            group.leave()
        }
        XCTAssertEqual(group.wait(timeout: .now() + 5), .success)
        XCTAssertEqual(try XCTUnwrap(tracker.rates(now: 102)).displayedFPS, 120, accuracy: 0.01)
        tracker.resetRates()
        XCTAssertNil(tracker.rates(now: 102))
        for i in 0...60 { tracker.recordPresentation(at: 110 + Double(i) / 60) }
        XCTAssertEqual(try XCTUnwrap(tracker.rates(now: 111)).displayedFPS, 60, accuracy: 0.01)
    }

    func testSpatialInputClampsInScalerGamutAndRetainsHDRHighlights() throws {
        let context = CIContext(options: [.workingColorSpace: NativeStreamVideoEffectsPolicy.workingColorSpace(hdr: false),
                                          .workingFormat: CIFormat.RGBAf])
        for (hdr, source, expected) in [(true, [Float(4), 0, 0, 1], [Float(4), 0, 0, 1]),
                                       (false, [Float(-0.5), 2, 0.5, 1], [Float(0), 1, 0.5, 1])] {
            let space = NativeStreamVideoEffectsPolicy.workingColorSpace(hdr: hdr)
            let image = source.withUnsafeBytes { CIImage(bitmapData: Data($0), bytesPerRow: 16,
                size: CGSize(width: 1, height: 1), format: .RGBAf, colorSpace: space) }
            let clamped = NativeStreamVideoEffectsPolicy.spatialInput(image: image, hdr: hdr)
            var values = [Float](repeating: 0, count: 4)
            values.withUnsafeMutableBytes { context.render(clamped, toBitmap: $0.baseAddress!, rowBytes: 16,
                bounds: image.extent, format: .RGBAf, colorSpace: space) }
            for component in 0..<4 {
                XCTAssertEqual(values[component], expected[component], accuracy: 0.005,
                    "Clamping must retain saturated BT.2020 HDR and bound SDR overshoot")
            }
        }
    }

    func testHDRMetalProgramRejectsUnsupportedFormatMatrixAndTransfer() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        var cache: CVMetalTextureCache?
        XCTAssertEqual(CVMetalTextureCacheCreate(nil,nil,device,nil,&cache),kCVReturnSuccess)
        let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat:.bgr10a2Unorm,width:16,height:8,mipmapped:false)
        descriptor.usage = .renderTarget
        let target = try XCTUnwrap(device.makeTexture(descriptor:descriptor))
        let destination = CGRect(x:0,y:0,width:16,height:8)
        for format in [kCVPixelFormatType_420YpCbCr8BiPlanarFullRange,kCVPixelFormatType_420YpCbCr10BiPlanarFullRange] {
            var allocation: CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil,16,8,format,
                [kCVPixelBufferIOSurfacePropertiesKey:[:],kCVPixelBufferMetalCompatibilityKey:true] as CFDictionary,&allocation),kCVReturnSuccess)
            let buffer = try XCTUnwrap(allocation)
            XCTAssertEqual(NativeStreamTenBitSurface.hasValidPlanes(buffer),
                format == kCVPixelFormatType_420YpCbCr10BiPlanarFullRange)
            func input() -> NativeStreamHDRMetalProgram.Input? {
                NativeStreamHDRMetalProgram.Input(buffer:buffer,cache:cache!,target:target,destination:destination)
            }
            CVBufferSetAttachment(buffer,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ,.shouldPropagate)
            CVBufferSetAttachment(buffer,kCVImageBufferYCbCrMatrixKey,kCVImageBufferYCbCrMatrix_ITU_R_709_2,.shouldPropagate)
            XCTAssertNil(input())
            CVBufferSetAttachment(buffer,kCVImageBufferYCbCrMatrixKey,kCVImageBufferYCbCrMatrix_ITU_R_2020,.shouldPropagate)
            if format == kCVPixelFormatType_420YpCbCr8BiPlanarFullRange { XCTAssertNil(input()) }
            else {
                XCTAssertNotNil(input())
                CVBufferSetAttachment(buffer,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_ITU_R_2100_HLG,.shouldPropagate)
                XCTAssertNotNil(input())
                CVBufferSetAttachment(buffer,kCVImageBufferTransferFunctionKey,kCVImageBufferTransferFunction_ITU_R_709_2,.shouldPropagate)
                XCTAssertNil(input())
            }
        }
        #if targetEnvironment(simulator)
        if #available(iOS 26.0, *) {
            XCTAssertFalse(NativeStreamMetal4HDRRenderer.isSupported(device:device))
            XCTAssertNil(NativeStreamMetal4HDRRenderer(device:device))
            XCTAssertNotNil(NativeStreamHDRMetalRenderer(device:device))
        }
        #endif
    }

    func testDirect444HDRMetalPreservesAlternatingFullResolutionChroma() throws {
        let device = try XCTUnwrap(MTLCreateSystemDefaultDevice())
        let queue = try XCTUnwrap(device.makeCommandQueue())
        let renderer = try XCTUnwrap(NativeStreamHDRMetalRenderer(device: device))
        for format in [kCVPixelFormatType_444YpCbCr10BiPlanarFullRange, kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange] {
            var buffer: CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil, 16, 8, format,
                [kCVPixelBufferIOSurfacePropertiesKey: [:], kCVPixelBufferMetalCompatibilityKey: true] as CFDictionary,
                &buffer), kCVReturnSuccess)
            let source = try XCTUnwrap(buffer)
            CVPixelBufferLockBaseAddress(source, [])
            for plane in 0..<2 {
                let base = try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(source, plane)).assumingMemoryBound(to: UInt16.self)
                let stride = CVPixelBufferGetBytesPerRowOfPlane(source, plane) / 2
                for y in 0..<8 {
                    for x in 0..<16 {
                        if plane == 0 { base[y * stride + x] = 512 << 6 }
                        else {
                            base[y * stride + x * 2] = 512 << 6
                            base[y * stride + x * 2 + 1] = UInt16(x.isMultiple(of: 2) ? 512 : 640) << 6
                        }
                    }
                }
            }
            CVPixelBufferUnlockBaseAddress(source, [])
            CVBufferSetAttachment(source, kCVImageBufferTransferFunctionKey, kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, .shouldPropagate)
            CVBufferSetAttachment(source, kCVImageBufferYCbCrMatrixKey, kCVImageBufferYCbCrMatrix_ITU_R_2020, .shouldPropagate)
            let descriptor = MTLTextureDescriptor.texture2DDescriptor(pixelFormat: .bgr10a2Unorm, width: 16, height: 8, mipmapped: false)
            descriptor.storageMode = .shared; descriptor.usage = [.renderTarget, .shaderRead]
            let output = try XCTUnwrap(device.makeTexture(descriptor: descriptor))
            let pass = MTLRenderPassDescriptor()
            pass.colorAttachments[0].texture = output
            pass.colorAttachments[0].loadAction = .clear; pass.colorAttachments[0].storeAction = .store
            let command = try XCTUnwrap(queue.makeCommandBuffer())
            XCTAssertTrue(renderer.encode(buffer: source, commandBuffer: command, descriptor: pass,
                destination: CGRect(x: 0, y: 0, width: 16, height: 8)))
            command.commit(); command.waitUntilCompleted()
            XCTAssertEqual(command.status, .completed)
            var pixels = [UInt32](repeating: 0, count: 16 * 8)
            pixels.withUnsafeMutableBytes { bytes in
                output.getBytes(bytes.baseAddress!, bytesPerRow: 16 * 4, from: MTLRegionMake2D(0, 0, 16, 8), mipmapLevel: 0)
            }
            let evenRed = Int((pixels[0] >> 20) & 1023), oddRed = Int((pixels[1] >> 20) & 1023)
            XCTAssertGreaterThan(oddRed - evenRed, 100, "The renderer must retain adjacent 4:4:4 chroma differences")
        }
    }

    @available(iOS 17.0, *)
    func testStrict444RejectsHostDowngradeAndOffersOnlyTenBit444Surfaces() throws {
        var format = NvstVideoToolboxDecoder.BitstreamFormat()
        format.bitDepth = 10; format.chroma = .yuv444
        XCTAssertNoThrow(try NvstVideoToolboxDecoder.validate444Bitstream(format))
        XCTAssertEqual(NvstVideoToolboxDecoder.preferredOutputPixelFormats(for: format, requiresTenBit444: true),
            [kCVPixelFormatType_444YpCbCr10BiPlanarFullRange, kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange])
        format.chroma = .yuv420
        XCTAssertThrowsError(try NvstVideoToolboxDecoder.validate444Bitstream(format))
        format.chroma = .yuv444; format.bitDepth = 8
        XCTAssertThrowsError(try NvstVideoToolboxDecoder.validate444Bitstream(format))
        format.bitDepth = 12
        XCTAssertThrowsError(try NvstVideoToolboxDecoder.validate444Bitstream(format))
    }

    func test444HDRHUDAndSurfaceValidationUseDecodedPixels() throws {
        for format in [kCVPixelFormatType_444YpCbCr10BiPlanarFullRange, kCVPixelFormatType_444YpCbCr10BiPlanarVideoRange] {
            var buffer: CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil, 16, 8, format,
                [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &buffer), kCVReturnSuccess)
            let pixels = try XCTUnwrap(buffer)
            XCTAssertTrue(NativeStreamTenBitSurface.preserves444(pixels))
            XCTAssertEqual(CVPixelBufferGetWidthOfPlane(pixels, 1), 16)
            XCTAssertEqual(CVPixelBufferGetHeightOfPlane(pixels, 1), 8)
            CVBufferSetAttachment(pixels, kCVImageBufferTransferFunctionKey,
                kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, .shouldPropagate)
            XCTAssertEqual(NativeStreamHDRTransfer.colorMode(in: pixels), "10-bit 4:4:4 HDR PQ")
        }
        var buffer: CVPixelBuffer?
        XCTAssertEqual(CVPixelBufferCreate(nil, 16, 8, kCVPixelFormatType_420YpCbCr10BiPlanarFullRange, nil, &buffer), kCVReturnSuccess)
        XCTAssertFalse(NativeStreamTenBitSurface.preserves444(try XCTUnwrap(buffer)))
        XCTAssertEqual(NativeStreamTenBitSurface.chroma(kCVPixelFormatType_420YpCbCr10BiPlanarFullRange), "4:2:0")
    }

    func testResumingHDRDoesNotReuseKnownSDRHostFormat() {
        var settings = AppSettings.default
        settings.hdrEnabled = true
        settings.preferredColorQuality = "8bit_420"
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for: settings), .tenBit420)
        XCTAssertFalse(StreamSettingsResolver.remoteColorMatches(color: .eightBit420, hdr: false, settings: settings))
        XCTAssertFalse(StreamSettingsResolver.remoteColorMatches(color: .tenBit420, hdr: false, settings: settings))
        XCTAssertTrue(StreamSettingsResolver.remoteColorMatches(color: .tenBit420, hdr: true, settings: settings))
        settings.preferredColorQuality = "10bit_444"
        XCTAssertFalse(StreamSettingsResolver.remoteColorMatches(color: .tenBit420, hdr: true, settings: settings))
        XCTAssertTrue(StreamSettingsResolver.remoteColorMatches(color: .tenBit444, hdr: true, settings: settings))
    }

    func test444ColorRequestUsesSeparateCloudMatchAndRTSPChromaEnums() throws {
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.preferredCodec = "H265"; settings.hdrEnabled = true
        let cloud = CloudMatchStreamingFeatureRequest.build(settings: settings,
            profile: StreamSettingsResolver.profile(for: settings), bitDepth: 10, chromaFormat: 2)
        XCTAssertEqual(cloud["bitDepth"] as? Int, 1)
        XCTAssertEqual(cloud["chromaFormat"] as? Int, 1)
        XCTAssertEqual(cloud["trueHdr"] as? Bool, true)
        let native = NvstRtspSdp.colorFormat(forColorQuality: StreamSettingsResolver.colorQuality(for: settings).rawValue)
        XCTAssertEqual(native.bitDepth, 10)
        XCTAssertEqual(native.chromaFormat, 3)
        let roundTrip = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(roundTrip.preferredColorQuality, "10bit_444")
        XCTAssertTrue(roundTrip.hdrEnabled)
    }

    func testPointerCaptureReleasesForControlsAndInactiveScene() {
        func capture(video: Bool = true, active: Bool = true, controls: Bool = false,
                     editing: Bool = false, guidance: Bool = false) -> Bool {
            NativeStreamPointerCapturePolicy.shouldCapture(videoActive: video, sceneActive: active,
                controlsVisible: controls, editing: editing, guidanceVisible: guidance)
        }
        XCTAssertTrue(capture())
        XCTAssertFalse(capture(video: false))
        XCTAssertFalse(capture(active: false))
        XCTAssertFalse(capture(controls: true))
        XCTAssertFalse(capture(editing: true))
        XCTAssertFalse(capture(guidance: true))
    }

    func testQuickStillTwoFingerTapIsRightClickButAPinchIsNot() {
        func tap(_ travel: [CGFloat], after duration: TimeInterval = 0.12) -> Bool {
            NativeStreamTouchView.isTwoFingerTap(travel: travel, duration: duration)
        }
        XCTAssertTrue(tap([4, 3]))
        XCTAssertFalse(tap([20, 3]), "a pinch, even one that came back to where it started")
        XCTAssertFalse(tap([2, 2], after: 0.6), "a held two-finger touch")
        XCTAssertFalse(tap([2]), "not two fingers")
    }

    @MainActor
    func testStreamPresentationOwnsPointerLockAndStatusBarAndReleasesOnTeardown() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        // Check the scene's actual status bar, in the app's main window.
        let window = try XCTUnwrap(scene.windows.first(where: \.isKeyWindow))
        let priorController = window.rootViewController
        // iPhone hides its status bar in landscape. iPad can show it in either orientation.
        if window.traitCollection.userInterfaceIdiom == .phone {
            scene.requestGeometryUpdate(.iOS(interfaceOrientations: .portrait))
            for _ in 0..<30 {
                if scene.interfaceOrientation.isPortrait { break }
                try await Task.sleep(nanoseconds: 100_000_000)
            }
            XCTAssertTrue(scene.interfaceOrientation.isPortrait)
        }
        func waitForStatusBar(hidden: Bool, file: StaticString = #filePath, line: UInt = #line) async throws {
            // UIKit updates the scene asynchronously, including its visibility animation.
            for _ in 0..<40 {
                if scene.statusBarManager?.isStatusBarHidden == hidden { return }
                try await Task.sleep(nanoseconds: 50_000_000)
            }
            XCTAssertEqual(scene.statusBarManager?.isStatusBarHidden, hidden, file: file, line: line)
        }
        try await waitForStatusBar(hidden: false)
        let presenter = NativeStreamPresentationController(content: AnyView(
            Color.black.background(NativeStreamPresentationPreferences(
                pointerCaptureRequested: true))))
        window.rootViewController = presenter
        window.makeKeyAndVisible()
        defer { presenter.tearDown(); window.rootViewController = priorController }
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(presenter.presentedViewController === presenter.host)
        XCTAssertTrue(presenter.host.prefersPointerLocked)
        // iPhone ignores the lock, so the stream also hides the pointer through its style.
        let pointer = try XCTUnwrap(presenter.host.view.interactions.compactMap { $0 as? UIPointerInteraction }.first)
        func pointerStyle() -> UIPointerStyle? {
            pointer.delegate?.pointerInteraction?(pointer, styleFor: UIPointerRegion(rect: presenter.host.view.bounds))
        }
        XCTAssertNotNil(pointerStyle())
        XCTAssertTrue(presenter.host.prefersStatusBarHidden)
        try await waitForStatusBar(hidden: true)

        // Revealing controls releases pointer lock but keeps the system bar hidden.
        presenter.host.rootView = AnyView(Color.black.background(NativeStreamPresentationPreferences(
            pointerCaptureRequested: false)))
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(presenter.presentedViewController === presenter.host)
        XCTAssertFalse(presenter.host.prefersPointerLocked)
        XCTAssertNil(pointerStyle())
        XCTAssertTrue(presenter.host.prefersStatusBarHidden)
        try await waitForStatusBar(hidden: true)

        presenter.host.rootView = AnyView(Color.black.background(NativeStreamPresentationPreferences(
            pointerCaptureRequested: true)))
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(presenter.host.prefersStatusBarHidden)
        try await waitForStatusBar(hidden: true)
        presenter.host.rootView = AnyView(Color.black)
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(presenter.host.prefersStatusBarHidden)
        try await waitForStatusBar(hidden: true)
        presenter.tearDown()
        XCTAssertFalse(presenter.host.prefersPointerLocked)
        XCTAssertFalse(presenter.host.prefersStatusBarHidden)
        try await waitForStatusBar(hidden: false)
    }

    func testDecodeCompletionHandlesEarlyReorderedAndFailedOutputsWithoutShiftingTiming() {
        var ledger = NvstDecodeCompletionLedger<Double>()
        ledger.register(frameIndex: 40, value: 100)
        // A callback runs before the submission function returns.
        XCTAssertEqual(ledger.take(frameIndex: 40), 100)
        XCTAssertEqual(ledger.count, 0)
        ledger.register(frameIndex: 41, value: 108)
        ledger.register(frameIndex: 42, value: 116)
        XCTAssertEqual(ledger.take(frameIndex: 42), 116)
        // A rejection removes only its own entry; the next callback keeps its start time.
        XCTAssertEqual(ledger.take(frameIndex: 41), 108)
        XCTAssertNil(ledger.take(frameIndex: 40))
        ledger.register(frameIndex: 43, value: 124)
        XCTAssertNil(ledger.take(frameIndex: 42))
        XCTAssertEqual(ledger.take(frameIndex: 43), 124)
        XCTAssertEqual(ledger.count, 0)
    }







    func testGameImportParsesNamesIDsAndFragmentLinks() throws {
        XCTAssertEqual(try GFNGameImportReference.parse(" Cubiscape 2 ").search, "Cubiscape 2")
        XCTAssertEqual(try GFNGameImportReference.parse("105389455").launchID, "105389455")
        let id = "73c174bd-ab5e-4be8-89df-e6fd59477d53"
        let reference = try GFNGameImportReference.parse("https://play.geforcenow.com/mall/#/game/\(id)?appId=105389455&store=STEAM")
        XCTAssertEqual(reference.catalogID, id)
        XCTAssertEqual(reference.launchID, "105389455")
        XCTAssertEqual(reference.store, "STEAM")
        XCTAssertThrowsError(try GFNGameImportReference.parse("https://store.steampowered.com/app/105389455"))
        XCTAssertThrowsError(try GFNGameImportReference.parse("https://play.geforcenow.com.attacker.example/game/\(id)"))
        XCTAssertThrowsError(try GFNGameImportReference.parse("https://play.geforcenow.com/"))
    }

    func testSharedGameRoundTripsTitleStoreAndGFNIdentifiers() throws {
        let game = CloudGame(id: "test", title: "A Game & Friends: + Edition", genre: "Cloud Game",
            platform: "EPIC", icon: "gamecontroller.fill", imageUrl: nil, launchAppId: "12345",
            launchOptions: [], uuid: "73c174bd-ab5e-4be8-89df-e6fd59477d53",
            summary: nil, longDescription: nil, publisher: nil, developer: nil, releaseDate: nil,
            featureLabels: nil, tags: nil, stores: nil, playType: nil, membershipTierLabel: nil,
            catalogSectionId: nil, catalogSectionTitle: nil, contentRatings: nil)
        let option = GameLaunchOption(storefront: "STEAM", appId: "105389455", supportedControls: nil)
        let url = try XCTUnwrap(GFNGameImportReference.shareURL(game: game, option: option))
        let reference = try GFNGameImportReference.parse(url.absoluteString)
        XCTAssertEqual(reference.launchID, option.appId)
        XCTAssertEqual(reference.store, option.storefront)
        XCTAssertEqual(reference.title, game.title)
        XCTAssertEqual(reference.catalogID, game.uuid)
        XCTAssertNil(reference.search)
    }

    func testLaunchLinkRestoresGameAndStore() throws {
        let restored = try GFNGameImportReference.parse("opennowios://launch/101606111?title=A%20Game%20%26%20Friends&store=EPIC")
        XCTAssertEqual(restored.launchID, "101606111")
        XCTAssertEqual(restored.store, "EPIC")
        XCTAssertEqual(restored.title, "A Game & Friends")
    }

    func test5080BadgeRequiresNvidiaReadyCollectionInsteadOfInstallToPlay() {
        let panels: [[String: Any]] = [["sections": [
            ["title": "Install-to-Play", "items": [["app": ["id": "unconfirmed"]]]],
            ["title": "GeForce RTX 5080 Ready", "items": [["app": ["id": "confirmed"]]]],
            ["title": "RTX ON", "items": [["app": ["id": "rtx-only"]]]]
        ]]]
        XCTAssertEqual(GFNCatalogFeatureParser.readyAppIDs(panels: panels), Set(["confirmed"]))
        XCTAssertTrue(GFNCatalogFeatureParser.readyAppIDs(panels: []).isEmpty)
    }

    func testCatalogFeatureFlagsRespectDisabledAndPerStoreCapabilities() {
        let steam: [String: Any] = ["gfn": ["features": [
            ["key": "RTX_ENABLED", "value": "true"],
            ["key": "HDR_ENABLED", "value": "false"],
            ["key": "SUPPORTED_HDR_VERSION", "values": ["HDR"]],
            ["key": "REFLEX_ENABLED", "value": true]
        ]]]
        let gog: [String: Any] = ["gfn": ["features": [
            ["key": "RTX_ENABLED", "value": "false"],
            ["key": "SUPPORTED_HDR_VERSION", "values": [String]()]
        ]]]
        XCTAssertEqual(GFNCatalogFeatureParser.labels(variant: steam), ["RTX", "HDR", "Reflex"])
        XCTAssertTrue(GFNCatalogFeatureParser.labels(variant: gog).isEmpty)
        XCTAssertTrue(GFNCatalogFeatureParser.labels(variant: [:]).isEmpty)
        XCTAssertEqual(Set(GFNCatalogFeatureParser.labels(app: ["variants": [steam, gog]])),
                       Set(["RTX", "HDR", "Reflex"]))
        XCTAssertFalse(GFNCatalogFeatureParser.labels(variant: steam).contains("RTX 5080 Ready"))
    }

    func testLaunchOptionDecodesCachedMetadataWithoutFeatureFlags() throws {
        let old = Data(#"{"storefront":"STEAM","appId":"101606111","supportedControls":["MOUSE"]}"#.utf8)
        let option = try JSONDecoder().decode(GameLaunchOption.self, from: old)
        XCTAssertNil(option.featureLabels)
        XCTAssertEqual(option.appId, "101606111")
    }

    func testHEVCOutputPreservesSourceBitDepthAndRejectsTruncatedSPS() {
        // SPS through bit_depth_chroma_minus8: one sublayer, 4:2:0, 16x16.
        func sps(depth: Int) -> Data {
            func ue(_ value: Int) -> String {
                let code = String(value + 1, radix: 2)
                return String(repeating: "0", count: code.count - 1) + code
            }
            var bits = "00000001" + String(repeating: "0", count: 96)
            bits += ue(0) + ue(1) + ue(16) + ue(16) + "0" + ue(depth - 8) + ue(depth - 8)
            while bits.count % 8 != 0 { bits += "0" }
            let chars = Array(bits)
            var result = Data([0x42, 0x01])
            var zeros = 0
            for offset in stride(from: 0, to: chars.count, by: 8) {
                let byte = UInt8(String(chars[offset..<offset + 8]), radix: 2)!
                if zeros >= 2 && byte <= 3 { result.append(3); zeros = 0 }
                result.append(byte)
                zeros = byte == 0 ? zeros + 1 : 0
            }
            return result
        }
        XCTAssertEqual(NativeStreamHEVCOutput.bitDepth(sps: sps(depth: 8)), 8)
        XCTAssertEqual(NativeStreamHEVCOutput.bitDepth(sps: sps(depth: 10)), 10)
        XCTAssertEqual(NativeStreamHEVCOutput.pixelFormat(sps: sps(depth: 8)), kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
        XCTAssertEqual(NativeStreamHEVCOutput.pixelFormat(sps: sps(depth: 10)), kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange)
        XCTAssertNil(NativeStreamHEVCOutput.bitDepth(sps: Data(sps(depth: 10).prefix(8))))
    }

    func testHUDColorModeUsesReceivedPixelsAndTransfer() throws {
        for format in [kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange,
                       kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange] {
            var buffer: CVPixelBuffer?
            XCTAssertEqual(CVPixelBufferCreate(nil, 16, 16, format, nil, &buffer), kCVReturnSuccess)
            let pixels = try XCTUnwrap(buffer)
            let depth = format == kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange ? "10-bit" : "8-bit"
            XCTAssertEqual(NativeStreamHDRTransfer.colorMode(in: pixels), "\(depth) SDR")
            for (transfer, suffix) in [(kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, "PQ"),
                                       (kCVImageBufferTransferFunction_ITU_R_2100_HLG, "HLG")] {
                CVBufferSetAttachment(pixels, kCVImageBufferTransferFunctionKey, transfer, .shouldPropagate)
                XCTAssertEqual(NativeStreamHDRTransfer.colorMode(in: pixels), "\(depth) HDR \(suffix)")
            }
        }
    }

    func testHDRHandshakeRequestsHDRAndBT2020WithoutChangingTenBitSDR() {
        for codec in [NativeStreamVideoCodec.av1, .h265, .h264] {
            for hdr in [false, true] {
                var settings = AppSettings.default
                settings.hdrEnabled = hdr
                settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
                let sdp = NativeStreamSDP.buildNvstSDP(
                    offerSDP: "", localAnswerSDP: "",
                    profile: StreamSettingsResolver.profile(for: settings), settings: settings, codec: codec)
                let supportsHDR = hdr && codec != .h264
                XCTAssertTrue(sdp.contains("a=video.dynamicRangeMode:\(supportsHDR ? 1 : 0)\n"))
                XCTAssertTrue(sdp.contains("a=video.encoderCscMode:\(supportsHDR ? 5 : 3)\n"))
                XCTAssertTrue(sdp.contains("a=video.bitDepth:\(codec == .h264 ? 8 : 10)\n"))
            }
        }
    }

    func testCloudMatchFeatureRequestExplicitlyRequestsHDRAndPreservesSDR() throws {
        var settings = AppSettings.default
        settings.preferredResolution = "2560x1600"
        settings.preferredFPS = 120
        settings.preferredCodec = "AV1"
        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        for hdr in [false, true] {
            settings.hdrEnabled = hdr
            let features = CloudMatchStreamingFeatureRequest.build(
                settings: settings, profile: StreamSettingsResolver.profile(for: settings),
                bitDepth: 10, chromaFormat: 0
            )
            XCTAssertEqual(features["bitDepth"] as? Int, 1)
            XCTAssertEqual(features["chromaFormat"] as? Int, 0)
            XCTAssertEqual(features["reflex"] as? Bool, true)
            XCTAssertNil(features["cloudGsync"])
            XCTAssertEqual(features["trueHdr"] as? Bool, hdr)
            for field in ["mouseMovementFlags", "hidDevices", "sdrColorSpace", "hdrColorSpace"] {
                XCTAssertNil(features[field], "\(field) is absent from the desktop request")
            }
            XCTAssertNoThrow(try JSONSerialization.data(withJSONObject: features))
        }
    }

    func testCloudMatchReflexUsesDesktopThreshold() {
        var settings = AppSettings.default
        for fps in [30, 60, 90, 120] {
            settings.preferredFPS = fps
            let features = CloudMatchStreamingFeatureRequest.build(
                settings: settings, profile: StreamSettingsResolver.profile(for: settings),
                bitDepth: 0, chromaFormat: 0
            )
            XCTAssertEqual(features["reflex"] as? Bool, fps >= 120)
        }
    }

    func testCloudMatchInternalRejectionExplainsThatDecoderHasNotStarted() {
        let error = NSError(domain: "OpenNOW.Session", code: 400, userInfo: [
            NSLocalizedDescriptionKey: #"{"requestStatus":{"statusDescription":"INTERNAL_ERROR_STATUS 8A8C0000","statusCode":4}}"#
        ])
        let message = OpenNOWErrorPresenter.message(for: error, fallback: "Launch failed")
        XCTAssertTrue(message.contains("8A8C0000"))
        XCTAssertTrue(message.contains("Video decoding has not started"))
    }

    func testNativeReceiverSettingMigratesOffAndRoundTrips() throws {
        let old = try JSONEncoder().encode(AppSettings.default)
        var object = try XCTUnwrap(JSONSerialization.jsonObject(with: old) as? [String: Any])
        object.removeValue(forKey: "experimentalNativeNVSTEnabled")
        let migrated = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: object))
        XCTAssertFalse(migrated.experimentalNativeNVSTEnabled)
        var native = migrated; native.experimentalNativeNVSTEnabled = true
        XCTAssertTrue(try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(native)).experimentalNativeNVSTEnabled)
        XCTAssertNotEqual(StreamSettingsResolver.sessionSignature(for: native), StreamSettingsResolver.sessionSignature(for: migrated))
        XCTAssertEqual(native.preferredResolution, migrated.preferredResolution)
        XCTAssertEqual(native.hdrEnabled, migrated.hdrEnabled)
    }

    func testNativeEndpointsRequireAdvertisedControlAndRetainExplicitHost() {
        XCTAssertEqual(NativeStreamNVSTConfiguration.endpoints(sessionObj: ["connectionInfo": [["port": 443, "usage": 1, "resourcePath": "/nvst/"]]], fallbackHost: "old.example"), [])
        XCTAssertEqual(NativeStreamNVSTConfiguration.endpoints(sessionObj: ["connectionInfo": [["port": 322, "usage": 16, "resourcePath": "rtsps://new.example:322"]]], fallbackHost: "old.example"), ["rtsps://new.example:322"])
    }

    func testNativeProvisioningMatchesAndroidTransportEnvelopeOnLaunchAndResume() throws {
        for action: Int? in [nil, 2] {
            var body: [String: Any] = ["sessionRequestData": [
                "streamerVersion": 1, "sdkVersion": "1.0", "enhancedStreamMode": 1,
                "secureRTSPSupported": false,
                "metaData": [["key": "GSStreamerType", "value": "WebRTC"], ["key": "wssignaling", "value": "1"]]
            ]]
            if let action { body["action"] = action; body["data"] = "RESUME" }
            let result = NativeStreamNVSTConfiguration.requestBody(body, enabled: true)
            let request = try XCTUnwrap(result["sessionRequestData"] as? [String: Any])
            XCTAssertEqual(request["streamerVersion"] as? String, "14")
            XCTAssertEqual(request["sdkVersion"] as? String, "2.0")
            XCTAssertEqual(request["enhancedStreamMode"] as? Int, 0)
            XCTAssertEqual(request["secureRTSPSupported"] as? Bool, true)
            XCTAssertEqual(request["requestedAudioFormat"] as? Int, 0)
            XCTAssertTrue(request["transport"] is NSNull)
            XCTAssertEqual(result["action"] as? Int, action)
        }
    }

    func testDisabledNativeProvisioningUsesNvidiaBrowserIdentityAndPreservesAllianceIdentity() throws {
        let headers = ["nv-client-streamer": "NVIDIA-CLASSIC", "nv-client-type": "NATIVE", "x-device-id": "stable-device"]
        for action: Int? in [nil, 2] {
            var body: [String: Any] = ["sessionRequestData": [
                "streamerVersion": 1, "sdkVersion": "1.0", "enhancedStreamMode": 1,
                "secureRTSPSupported": false, "clientPlatformName": "windows",
                "enablePersistingInGameSettings": true, "deviceHashId": "stable-device",
                "appLaunchMode": 2,
                "metaData": [["key": "GSStreamerType", "value": "WebRTC"]]
            ]]
            if let action { body["action"] = action; body["data"] = "RESUME" }
            for base in ["https://prod.cloudmatchbeta.nvidiagrid.net", "https://cloudmatch.nvidiagrid.net", "https://alliance.example", "https://cloudmatch.nvidiagrid.net.attacker.example"] {
                for enabled in [false, true] {
                    let browser = !enabled && URL(string: base)?.host?.hasSuffix("nvidiagrid.net") == true
                    let result = NativeStreamNVSTConfiguration.requestBody(body, enabled: enabled, streamingBaseURL: base)
                    let request = try XCTUnwrap(result["sessionRequestData"] as? [String: Any])
                    let actualHeaders = NativeStreamNVSTConfiguration.requestHeaders(headers, enabled: enabled, streamingBaseURL: base)
                    XCTAssertEqual(actualHeaders["nv-client-streamer"], browser ? "WEBRTC" : "NVIDIA-CLASSIC")
                    XCTAssertEqual(actualHeaders["nv-client-type"], browser ? "BROWSER" : "NATIVE")
                    XCTAssertEqual(actualHeaders["x-device-id"], "stable-device")
                    XCTAssertEqual(request["clientPlatformName"] as? String, browser ? "browser" : "windows")
                    XCTAssertEqual(request["enablePersistingInGameSettings"] as? Bool, !browser)
                    XCTAssertEqual(request["secureRTSPSupported"] as? Bool, enabled)
                    XCTAssertEqual(request["deviceHashId"] as? String, "stable-device")
                    XCTAssertEqual(request["appLaunchMode"] as? Int, 2)
                    XCTAssertEqual(result["action"] as? Int, action)
                    if !enabled {
                        XCTAssertEqual(request["streamerVersion"] as? Int, 1)
                        XCTAssertEqual(request["sdkVersion"] as? String, "1.0")
                        XCTAssertEqual(request["enhancedStreamMode"] as? Int, 1)
                        XCTAssertEqual(request["metaData"] as? [[String: String]], [["key": "GSStreamerType", "value": "WebRTC"]])
                    }
                }
            }
        }
    }

    func testNativeProvisioningPreservesQualityAndIdentityOnLaunchAndResume() throws {
        for action: Int? in [nil, 2] {
            var body: [String: Any] = ["sessionRequestData": [
                "deviceHashId": "stable-device", "secureRTSPSupported": false,
                "clientRequestMonitorSettings": [["widthInPixels": 3840, "heightInPixels": 2160, "framesPerSecond": 120, "sdrHdrMode": 1]],
                "requestedStreamingFeatures": ["bitDepth": 1, "trueHdr": true],
                "metaData": [["key": "GSStreamerType", "value": "WebRTC"], ["key": "wssignaling", "value": "1"]]
            ]]
            if let action { body["action"] = action; body["data"] = "RESUME" }
            let original = try JSONSerialization.data(withJSONObject: NativeStreamNVSTConfiguration.requestBody(body, enabled: false), options: .sortedKeys)
            XCTAssertEqual(original, try JSONSerialization.data(withJSONObject: body, options: .sortedKeys))
            let converted = NativeStreamNVSTConfiguration.requestBody(body, enabled: true)
            let native = try XCTUnwrap(converted["sessionRequestData"] as? [String: Any])
            let before = try XCTUnwrap(body["sessionRequestData"] as? [String: Any])
            XCTAssertEqual(native["secureRTSPSupported"] as? Bool, true)
            XCTAssertEqual(native["deviceHashId"] as? String, "stable-device")
            for key in ["clientRequestMonitorSettings", "requestedStreamingFeatures"] {
                XCTAssertEqual(try JSONSerialization.data(withJSONObject: native[key]!, options: .sortedKeys), try JSONSerialization.data(withJSONObject: before[key]!, options: .sortedKeys))
            }
            XCTAssertEqual(native["metaData"] as? [[String: String]], [["key": "wssignaling", "value": "1"]])
            XCTAssertEqual(converted["action"] as? Int, action)
        }
    }

    func testNativeInputRebasesKeyboardAndGamepadTimestamps() throws {
        let encoder = NativeStreamInputEncoder()
        encoder.setProtocolVersion(4)
        let key = encoder.encodeKeyDown(mapping: .init(virtualKey: 0x41, scanCode: 0x1e), modifiers: 1)
        let outputs = try NativeStreamNVSTInput.translate(key, timestamp: 12345, sequence: 2)
        guard case .control(let command) = outputs.first else { return XCTFail("Expected keyboard command") }
        XCTAssertEqual(command.code, .remoteInput)
        // The native keyboard envelope has a LE session timestamp at its tail.
        XCTAssertEqual(Array(command.payload.suffix(8)), [0x39, 0x30, 0, 0, 0, 0, 0, 0])
        XCTAssertEqual(Array(command.payload[16..<20]), [0, 0x41, 0, 1])
        XCTAssertThrowsError(try NativeStreamNVSTInput.translate(Data([0x23, 1, 2]), timestamp: 0, sequence: 0))
        // Web client gamepad event, explicit player slot 1 and bitmap 3.
        var pad = [UInt8](repeating: 0, count: 38)
        pad[0] = 12; pad[6] = 1; pad[8] = 3; pad[12] = 0; pad[13] = 0x10
        let translated = try NativeStreamNVSTInput.translate(Data(pad), timestamp: 54321, sequence: 7)
        guard case .gamepad(let packet) = translated.first else { return XCTFail("Expected gamepad packet") }
        XCTAssertEqual(packet.gamepadIndex, 1); XCTAssertEqual(packet.connectedBitmap, 0x0303)
        XCTAssertEqual(packet.timestampMicroseconds, 54321); XCTAssertEqual(packet.buttons, 0x1000)
    }

    @available(iOS 17.0, *)
    func testNativeAV1PreservesHDRColorAndNeverRequestsEightBitOutputForTenBit() throws {
        let data = try XCTUnwrap(Data(base64Encoded: "EgAKDQAAAAM3+ObXyoSIBIIyDxAAgAAAAEsPxmwcv/+vVg=="))
        let sequence = try XCTUnwrap(NvstAv1Obu.units(in: data)?.first { $0.type == NvstAv1Obu.sequenceHeaderType })
        let header = try XCTUnwrap(NvstAv1Obu.parseSequenceHeader(data.subdata(in: sequence.payloadOffset..<(sequence.payloadOffset+sequence.payloadLength))))
        XCTAssertEqual(header.bitDepth, 10); XCTAssertEqual(header.colorPrimaries, 9)
        XCTAssertEqual(header.transferCharacteristics, 16); XCTAssertEqual(header.matrixCoefficients, 9)
        var format = NvstVideoToolboxDecoder.BitstreamFormat(); format.bitDepth = 10
        let output = NvstVideoToolboxDecoder.preferredOutputPixelFormats(for: format)
        XCTAssertFalse(output.contains(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange))
        XCTAssertFalse(output.contains(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange))
    }

    func testAV1ConfigurationParsesRealSDRAndHDRSamples() throws {
        // libaom encodes of a 128x72 flat frame; the HDR frame uses Y=600, UV=512.
        for (encoded, depth, primaries, transfer) in [
            ("EgAKDQAAAAM3+ObXyICAgIIyDxAAgAAAAEsX2PkL//rC4A==", 8, 1, 1),
            ("EgAKDQAAAAM3+ObXyoSIBIIyDxAAgAAAAEsPxmwcv/+vVg==", 10, 9, 16)
        ] {
            let data = try XCTUnwrap(Data(base64Encoded: encoded))
            let config = try XCTUnwrap(NativeStreamAV1Configuration.parse(data))
            XCTAssertEqual(config.width, 128)
            XCTAssertEqual(config.height, 72)
            XCTAssertEqual(config.bitDepth, depth)
            XCTAssertEqual(config.primaries, primaries)
            XCTAssertEqual(config.transfer, transfer)
            XCTAssertEqual(config.matrix, primaries)
            XCTAssertEqual(config.codecConfiguration.prefix(4), Data([0x81, 0, depth == 10 ? 0x4c : 0x0c, 0]))
            XCTAssertEqual(config.subsamplingX, 1)
            XCTAssertEqual(config.subsamplingY, 1)
            // Canonical configOBUs must round-trip, including a missing size field.
            var withoutSize = config.sequenceOBU
            withoutSize[0] &= ~2
            withoutSize.remove(at: 1)
            XCTAssertEqual(try NativeStreamAV1Configuration.parse(withoutSize), config)
            for length in 3..<17 {
                XCTAssertThrowsError(try NativeStreamAV1Configuration.parse(Data(data.prefix(length))))
            }
        }
        XCTAssertThrowsError(try NativeStreamAV1Configuration.parse(Data([0x8a, 1, 0])))
        XCTAssertThrowsError(try NativeStreamAV1Configuration.parse(Data([0x0a, 0x80])))
    }

    func testHDRPixelBufferBridgePreservesTenBitValuesAndColorAttachments() throws {
        var buffer: CVPixelBuffer?
        XCTAssertEqual(CVPixelBufferCreate(kCFAllocatorDefault, 16, 8,
            kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange,
            [kCVPixelBufferIOSurfacePropertiesKey: [:]] as CFDictionary, &buffer), kCVReturnSuccess)
        let source = try XCTUnwrap(buffer)
        CVPixelBufferLockBaseAddress(source, [])
        let pixels = try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(source, 0)).assumingMemoryBound(to: UInt16.self)
        pixels[0] = 601 << 6
        CVPixelBufferUnlockBaseAddress(source, [])
        CVBufferSetAttachment(source, kCVImageBufferColorPrimariesKey,
            kCVImageBufferColorPrimaries_ITU_R_2020, .shouldPropagate)
        CVBufferSetAttachment(source, kCVImageBufferTransferFunctionKey,
            kCVImageBufferTransferFunction_SMPTE_ST_2084_PQ, .shouldPropagate)
        let frame = RTCVideoFrame(buffer: RTCCVPixelBuffer(pixelBuffer: source), rotation: ._0, timeStampNs: 0)
        let output = try XCTUnwrap(NativeStreamFramePixelBufferBridge().pixelBuffer(for: frame))
        XCTAssertTrue(output === source)
        XCTAssertEqual(CVPixelBufferGetPixelFormatType(output), kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange)
        XCTAssertEqual(NativeStreamHDRTransfer.detect(in: output), .pq)
        CVPixelBufferLockBaseAddress(output, .readOnly)
        XCTAssertEqual(try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(output, 0)).assumingMemoryBound(to: UInt16.self)[0] >> 6, 601)
        CVPixelBufferUnlockBaseAddress(output, .readOnly)
    }

    func testCloudMatchColorReplyRecognizesTenBitEnumsAndSDRDowngrade() {
        XCTAssertEqual(CloudMatchStreamingFeatureRequest.normalizedColorQuality(bitDepth: 1, chromaFormat: 0), .tenBit420)
        XCTAssertEqual(CloudMatchStreamingFeatureRequest.normalizedColorQuality(bitDepth: 1, chromaFormat: 1), .tenBit444)
        XCTAssertEqual(CloudMatchStreamingFeatureRequest.normalizedColorQuality(bitDepth: 0, chromaFormat: 0), .eightBit420)
        XCTAssertEqual(CloudMatchStreamingFeatureRequest.normalizedColorQuality(bitDepth: 0, chromaFormat: 1), .eightBit444)
        XCTAssertNil(CloudMatchStreamingFeatureRequest.normalizedColorQuality(bitDepth: nil, chromaFormat: nil))
    }

    func testCloudMatchUsesEnumsForTenBitAnd444WhileSDPUsesLiteralDepth() {
        var settings = AppSettings.default
        for color in StreamColorQuality.allCases {
            settings.preferredColorQuality = color.rawValue
            let features = CloudMatchStreamingFeatureRequest.build(settings: settings,
                profile: StreamSettingsResolver.profile(for: settings),
                bitDepth: color.bitDepth, chromaFormat: color.chromaFormat)
            XCTAssertEqual(features["bitDepth"] as? Int, color == .tenBit420 || color == .tenBit444 ? 1 : 0)
            XCTAssertEqual(features["chromaFormat"] as? Int, color == .eightBit444 || color == .tenBit444 ? 1 : 0)
        }
        settings.preferredColorQuality = StreamColorQuality.eightBit420.rawValue
        settings.hdrEnabled = true
        let sdp = NativeStreamSDP.buildNvstSDP(offerSDP: "", localAnswerSDP: "",
            profile: StreamSettingsResolver.profile(for: settings), settings: settings, codec: .av1)
        XCTAssertTrue(sdp.contains("a=video.bitDepth:10"))
    }

    func testAV1HeaderScannerSkipsLargeFramePayloadAndHandlesSlicedData() throws {
        let sequence = try XCTUnwrap(Data(base64Encoded: "EgAKDQAAAAM3+ObXyoSIBIIyDxAAgAAAAEsPxmwcv/+vVg=="))
        let expected = try XCTUnwrap(NativeStreamAV1Configuration.parse(sequence))
        // A sized frame OBU containing 512 KiB of compressed bytes must be skipped,
        // not interpreted as configuration. Follow it with a genuine sequence header.
        var bytes = Data([0x32, 0x80, 0x80, 0x20])
        bytes.append(Data(repeating: 0xff, count: 512 * 1024))
        XCTAssertNil(try NativeStreamAV1Configuration.parse(bytes))
        bytes.append(sequence)
        XCTAssertEqual(try NativeStreamAV1Configuration.parse(bytes), expected)
        var padded = Data([0xff, 0xff])
        padded.append(bytes)
        XCTAssertEqual(try NativeStreamAV1Configuration.parse(padded.dropFirst(2)), expected)
    }

    func testAsyncDecodeAdmissionBoundsWorkAndReturnsEachSlotOnce() throws {
        let admission = NativeStreamDecodeAdmission(maximumInFlight: 2)
        let first = try XCTUnwrap(admission.acquire(timeout: .now()))
        let second = try XCTUnwrap(admission.acquire(timeout: .now()))
        XCTAssertNil(admission.acquire(timeout: .now()), "Cannot accumulate a hardware decode backlog")
        first.complete()
        first.complete() // An error return and callback must not release two slots.
        let third = try XCTUnwrap(admission.acquire(timeout: .now()))
        XCTAssertNil(admission.acquire(timeout: .now()))
        second.complete()
        third.complete()
        var cancelled = try XCTUnwrap(admission.acquire(timeout: .now())) as NativeStreamDecodeAdmission.Permit?
        cancelled = nil // A cancelled callback returns admission when released.
        XCTAssertNil(cancelled)
        let recovered = try XCTUnwrap(admission.acquire(timeout: .now()))
        let other = try XCTUnwrap(admission.acquire(timeout: .now()))
        XCTAssertNil(admission.acquire(timeout: .now()))
        recovered.complete()
        other.complete()
    }

    func testRendererDropsBacklogAndResumesWithNewestFrame() throws {
        let mailbox = NativeStreamLatestFrameMailbox<Int>()
        mailbox.offer(1)
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 1)
        mailbox.offer(2)
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 2)
        // Simulate a stalled GPU while decoded video continues arriving.
        for frame in 3...240 { mailbox.offer(frame) }
        XCTAssertNil(mailbox.take(), "GPU submissions stay bounded")
        mailbox.complete()
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 240, "Resume at the latest frame, without replaying stale video")
        mailbox.complete()
        mailbox.complete()
        XCTAssertNil(mailbox.take(), "A display tick must not resubmit the same frame")
        mailbox.offer(241)
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 241)
        mailbox.complete()
    }

    func testTwoFramesThatArriveTogetherAreBothShownWhenTheScreenOutpacesTheStream() throws {
        // A 60 fps stream on a 120 Hz screen keeps two; on a 60 Hz screen, or at 120 fps, one.
        XCTAssertEqual(nativeStreamWaitingFrameCapacity(streamFPS: 60, displayMaximumFPS: 120), 2)
        XCTAssertEqual(nativeStreamWaitingFrameCapacity(streamFPS: 60, displayMaximumFPS: 60), 1)
        XCTAssertEqual(nativeStreamWaitingFrameCapacity(streamFPS: 120, displayMaximumFPS: 120), 1)
        XCTAssertEqual(nativeStreamWaitingFrameCapacity(streamFPS: 90, displayMaximumFPS: 120), 1)

        let mailbox = NativeStreamLatestFrameMailbox<Int>(maximumInFlight: 3)
        mailbox.setCapacity(2)
        // Two frames land between the same pair of ticks: neither pushes the other out.
        XCTAssertFalse(mailbox.offer(1))
        XCTAssertFalse(mailbox.offer(2))
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 1, "The older frame is shown first")
        mailbox.complete()
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 2, "The newer one follows on the next tick")
        mailbox.complete()
        XCTAssertNil(mailbox.take())

        // A third in the same gap pushes out the oldest, so the wait never grows past two.
        XCTAssertFalse(mailbox.offer(3))
        XCTAssertFalse(mailbox.offer(4))
        XCTAssertTrue(mailbox.offer(5))
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 4)
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 5)
        mailbox.complete(); mailbox.complete()

        // Going back to one keeps only the newest of what was waiting.
        mailbox.offer(6); mailbox.offer(7)
        mailbox.setCapacity(1)
        XCTAssertEqual(try XCTUnwrap(mailbox.take()).frame, 7)
        XCTAssertNil(mailbox.take())
        mailbox.complete()
    }

    func testFramesThatArriveInABurstAreDueAtTheirCapturePace() {
        var schedule = NativeStreamPlayoutSchedule()
        let tick: UInt32 = 1_500 // one 60 fps frame on the 90 kHz clock
        let frame = 1.0 / 60
        // Starts just below the wrap of the 32-bit timestamp, which must not disturb the pace.
        var timestamp = UInt32.max - 4 * tick
        var dues: [TimeInterval] = []
        // Six frames on time, then nothing for 100 ms, then the five held back all at once.
        for index in 0..<6 {
            dues.append(schedule.due(arrival: 10 + Double(index) * frame, timestamp: timestamp, delay: 0.115))
            timestamp &+= tick
        }
        let burstArrival = 10 + 5 * frame + 0.1
        for _ in 0..<5 {
            dues.append(schedule.due(arrival: burstArrival, timestamp: timestamp, delay: 0.115))
            timestamp &+= tick
        }
        // Every frame is due 115 ms after it would have arrived on time: one frame apart.
        for (index, due) in dues.enumerated() {
            XCTAssertEqual(due, 10 + Double(index) * frame + 0.115, accuracy: 0.000_1)
        }
        // The last of the burst was the closest to on time: it was due five frames after the last
        // on-time one, and arrived 100 ms after that.
        XCTAssertEqual(schedule.lastLateness, 0.1 - 5 * frame, accuracy: 0.000_1)
        // With no hold a frame is never due later than its arrival.
        XCTAssertLessThanOrEqual(schedule.due(arrival: burstArrival + 0.01, timestamp: timestamp, delay: 0), burstArrival + 0.01)
    }

    /// The case from real reports: a 60 fps stream while the radio leaves the channel for ~100 ms
    /// twice a second, shown on a 120 Hz panel. Without a hold most of each burst is never shown and
    /// the picture stops for the length of each pause; holding frames by a little more than the pause
    /// shows every frame, evenly.
    func testHoldingFramesShowsABurstyStreamEvenly() {
        struct Outcome { var shown = 0; var longestGap = 0.0 }
        func play(delay: TimeInterval) -> Outcome {
            let fps = 60, frame = 1.0 / 60, tick = 1.0 / 120
            let mailbox = NativeStreamLatestFrameMailbox<Int>(maximumInFlight: 3)
            mailbox.setCapacity(delay > 0 ? nativeStreamHeldFrameCapacity(delay: delay, streamFPS: fps)
                                          : nativeStreamWaitingFrameCapacity(streamFPS: fps, displayMaximumFPS: 120))
            var schedule = NativeStreamPlayoutSchedule()
            // Arrival of each of 300 frames (5 s): on time, except that the radio is away for
            // 100 ms at 0.2 s and 0.7 s into every second, and what was sent meanwhile lands at once.
            let arrivals: [TimeInterval] = (0..<300).map { index in
                let sent = Double(index) * frame
                let second = sent.rounded(.down), within = sent - second
                for start in [0.2, 0.7] where within >= start && within < start + 0.1 {
                    return second + start + 0.1
                }
                return sent
            }
            var outcome = Outcome()
            var lastShown: TimeInterval?
            var next = 0
            var now = 0.0
            while now < 5.5 {
                while next < arrivals.count, arrivals[next] <= now {
                    let due = schedule.due(arrival: arrivals[next], timestamp: UInt32(next * 1_500), delay: delay)
                    mailbox.offer(next, due: delay > 0 ? due : 0)
                    next += 1
                }
                if mailbox.take(now: now) != nil {
                    mailbox.complete()
                    outcome.shown += 1
                    if let lastShown, now < 5 { outcome.longestGap = max(outcome.longestGap, now - lastShown) }
                    lastShown = now
                }
                now += tick
            }
            return outcome
        }
        let unsmoothed = play(delay: 0)
        let smoothed = play(delay: 0.115)
        XCTAssertLessThan(unsmoothed.shown, 260)
        XCTAssertGreaterThan(unsmoothed.longestGap, 0.09)
        XCTAssertEqual(smoothed.shown, 300)
        XCTAssertLessThan(smoothed.longestGap, 0.03)
    }

    /// Runs frames arriving at `arrivals` through a 120 Hz display clock and returns the gaps
    /// between the frames shown, in refreshes, and how many times a frame was made to wait.
    private func refreshGaps(arrivals: [TimeInterval], paced: Bool, refresh: TimeInterval = 1.0 / 120,
                             frame: TimeInterval = 1.0 / 60) -> (gaps: [Int], waits: Int) {
        var pacer = NativeStreamFramePacer()
        var waiting: [TimeInterval] = []
        var next = 0
        var shown: [Int] = []
        var waits = 0
        let last = Int(((arrivals.last ?? 0) / refresh).rounded(.up)) + 4
        for tick in 0...last {
            let now = Double(tick) * refresh
            while next < arrivals.count, arrivals[next] <= now {
                waiting.append(arrivals[next])
                next += 1
            }
            // The renderer keeps two waiting frames on a screen this much faster than the stream.
            if waiting.count > 2 { waiting.removeFirst(waiting.count - 2) }
            guard !waiting.isEmpty else { continue }
            let target = now + refresh
            if paced, !pacer.shouldShow(target: target, refresh: refresh, frame: frame, waiting: waiting.count,
                                        age: now - waiting[0]) {
                waits += 1
                continue
            }
            waiting.removeFirst()
            pacer.shown(target: target)
            shown.append(tick)
        }
        return (zip(shown.dropFirst(), shown).map { $0 - $1 }, waits)
    }

    func testFramesThatStraddleARefreshAreShownEvenlyOnlyWhenPaced() {
        let refresh = 1.0 / 120
        // A 60 fps stream whose frames land a millisecond before and after a refresh in turn.
        let arrivals = (0..<120).map { Double($0) * 2 * refresh + 0.05 + ($0.isMultiple(of: 2) ? 0.001 : -0.001) }
        let unpaced = refreshGaps(arrivals: arrivals, paced: false)
        XCTAssertEqual(Set(unpaced.gaps), [1, 3])
        let paced = refreshGaps(arrivals: arrivals, paced: true)
        XCTAssertEqual(Set(paced.gaps), [2])
        XCTAssertEqual(paced.gaps.count, arrivals.count - 1)
    }

    func testPacingDoesNotDelayFramesThatAreOnTimeLateOrBackedUp() {
        let refresh = 1.0 / 120
        // Frames that land mid-refresh at the stream's pace never wait.
        let steady = (0..<60).map { Double($0) * 2 * refresh + 0.054 }
        XCTAssertEqual(refreshGaps(arrivals: steady, paced: true).waits, 0)

        // A game running at 40 fps sends a frame every three refreshes: none is early.
        let slow = (0..<40).map { Double($0) * 3 * refresh + 0.054 }
        let slowResult = refreshGaps(arrivals: slow, paced: true)
        XCTAssertEqual(slowResult.waits, 0)
        XCTAssertEqual(Set(slowResult.gaps), [3])

        // One frame a whole frame late, arriving together with the one behind it: the late one is
        // shown at once and so is the one that queued behind it, so the picture does not stay a
        // frame behind. The frames after them are even again.
        var burst = (0..<30).map { Double($0) * 2 * refresh + 0.054 }
        burst[10] = burst[11]
        let unpaced = refreshGaps(arrivals: burst, paced: false)
        let paced = refreshGaps(arrivals: burst, paced: true)
        XCTAssertEqual(Array(unpaced.gaps[8...12]), [2, 4, 1, 1, 2])
        XCTAssertEqual(Array(paced.gaps[8...12]), [2, 4, 1, 2, 2])
        XCTAssertEqual(Set(paced.gaps[11...]), [2])

        // On a screen no faster than the stream there is nothing to pace.
        var pacer = NativeStreamFramePacer()
        pacer.shown(target: 1)
        XCTAssertTrue(pacer.shouldShow(target: 1 + 1.0 / 60, refresh: 1.0 / 60, frame: 1.0 / 60, waiting: 1, age: 0))
    }

    func testPacingGivesBackItsDelayOnceEveryFrameHasBeenEarly() {
        let refresh = 1.0 / 120
        // One late frame moves the schedule a refresh later; every frame after it is then early.
        var arrivals = (0..<600).map { Double($0) * 2 * refresh + 0.054 }
        arrivals[5] += refresh
        let result = refreshGaps(arrivals: arrivals, paced: true)
        XCTAssertEqual(result.gaps[4], 3)
        // Held evenly for the recovery period, then one short frame and no more waiting.
        let short = try? XCTUnwrap(result.gaps.firstIndex(of: 1))
        let expected = 5 + Int((NativeStreamFramePacer.recoverAfter * 60).rounded(.up))
        XCTAssertEqual(short, expected)
        XCTAssertEqual(result.gaps.filter { $0 != 2 }, [3, 1])
        XCTAssertEqual(result.waits, expected - 5)
    }

    func testShownFramesAreCountedByRefreshesAndBySlip() {
        let meter = NativeStreamFrameCadenceMeter()
        meter.setStreamFrameRate(60)
        let refresh = 1.0 / 120
        meter.noteTick(time: 10, interval: refresh)
        meter.noteTick(time: 10 + refresh, interval: refresh, delay: 0.004)
        // Shown 2, 3, 1 and 4 refreshes apart; the last reached the screen a refresh after its own.
        var time = 20.0
        meter.observe(time: time, target: time)
        for (gap, slip) in [(2, 0), (3, 0), (1, 0), (4, 1)] {
            time += Double(gap) * refresh
            meter.observe(time: time, target: time - Double(slip) * refresh)
        }
        meter.notePaced()
        meter.noteDrawableWait(milliseconds: 1)
        meter.noteDrawableWait(milliseconds: 6)
        meter.noteGPU(milliseconds: 3)
        var window = meter.drain()
        XCTAssertEqual(window.gapsInRefreshes, [0, 1, 1, 1, 1, 0])
        XCTAssertEqual(window.unevenGaps, 3)
        XCTAssertEqual(window.presentedLate, [4, 1, 0, 0])
        XCTAssertEqual(window.paced, 1)
        XCTAssertEqual(window.longestTickDelayMs, 4, accuracy: 0.001)
        XCTAssertEqual(window.drawableWaits, 1)
        XCTAssertEqual(window.longestDrawableWaitMs, 6)
        XCTAssertEqual(window.longestGpuMs, 3)

        // Frames the server captured late are told apart from frames that arrived late.
        var schedule = NativeStreamPlayoutSchedule()
        _ = schedule.due(arrival: 1, timestamp: 0, delay: 0)
        XCTAssertEqual(schedule.lastCaptureGap, 0)
        _ = schedule.due(arrival: 1.05, timestamp: 3_000, delay: 0)
        XCTAssertEqual(schedule.lastCaptureGap, 1.0 / 30, accuracy: 0.000_01)
        let arrivals = NativeStreamFrameCadenceMeter()
        arrivals.setStreamFrameRate(60)
        arrivals.noteSourceGap(seconds: 1.0 / 60)
        arrivals.noteSourceGap(seconds: schedule.lastCaptureGap)
        let arrived = arrivals.drain()
        XCTAssertEqual(arrived.sourceLongGaps, 1)

        var total = NativeStreamFrameCadence()
        total.add(window)
        window.presentedLate = [0, 0, 2, 1]
        total.add(window)
        XCTAssertEqual(total.gapsInRefreshes, [0, 2, 2, 2, 2, 0])
        let row = SessionTimelineRow(StreamRuntimeSample(timestamp: 0, arrivedCadence: arrived, shownCadence: window),
                                     offsetSeconds: 0)
        let columns = SessionTimelineRow.columns
        func value(_ name: String) -> Int { row.values[columns.firstIndex(of: name)!] }
        XCTAssertEqual(value("sourceStutters"), 1)
        XCTAssertEqual(value("unevenFrames"), 3)
        XCTAssertEqual(value("presentedOneLate"), 0)
        XCTAssertEqual(value("presentedTwoLate"), 3)
        XCTAssertEqual(value("pacedFrames"), 1)
        XCTAssertEqual(value("longestTickDelayMs"), 4)
        XCTAssertEqual(value("longestDrawableWaitMs"), 6)
        XCTAssertEqual(value("longestGpuMs"), 3)
    }

    func testWiFiPauseSmoothingOnlyHoldsFramesWhilePausesKeepHappening() {
        var smoothing = NativeStreamWiFiPauseSmoothing()
        // Ordinary small gaps, and one pause on its own, change nothing.
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 40), 0)
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 104), 0)
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 0), 0)
        // Two seconds in a row with a pause turn it on, a little longer than the longest pause.
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 98), 0)
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 104), 119)
        // It follows the longest pause, within its range.
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 679), 150)
        // It stays on through four quiet seconds and turns off on the fifth.
        for _ in 0..<4 { XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 0), 150) }
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 0), 0)
        // And it starts over from scratch.
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 85), 0)
        XCTAssertEqual(smoothing.record(longestSilenceMilliseconds: 85), 100)
    }

    func testTheMailboxHoldsAFrameUntilItIsDue() {
        let mailbox = NativeStreamLatestFrameMailbox<Int>(maximumInFlight: 4)
        mailbox.setCapacity(8)
        mailbox.offer(1, due: 1.0)
        mailbox.offer(2, due: 1.1)
        XCTAssertFalse(mailbox.hasDue(at: 0.9))
        XCTAssertNil(mailbox.take(now: 0.9))
        XCTAssertEqual(mailbox.take(now: 1.0)?.frame, 1)
        mailbox.complete()
        // Late: of the frames already due only the newest two are kept.
        mailbox.offer(3, due: 1.2); mailbox.offer(4, due: 1.3); mailbox.offer(5, due: 2.0)
        XCTAssertEqual(mailbox.take(now: 1.5)?.frame, 3)
        mailbox.complete()
        XCTAssertEqual(mailbox.take(now: 1.5)?.frame, 4)
        mailbox.complete()
        XCTAssertNil(mailbox.take(now: 1.5))
        // Releasing the hold makes everything waiting due at once.
        mailbox.releaseHeldFrames()
        XCTAssertEqual(mailbox.take(now: 0)?.frame, 5)
        mailbox.complete()
        // Without due times it behaves as before: oldest first, whenever asked.
        mailbox.offer(6); mailbox.offer(7)
        XCTAssertEqual(mailbox.take()?.frame, 6)
        mailbox.complete()
    }

    func testASocketThatGoesQuietForAFramesTurnIsCountedAsANetworkSilence() throws {
        var meter = NvstSocketSilenceMeter()
        let ms: UInt64 = 1_000_000
        // Packets flowing every couple of milliseconds, then nothing for 110 ms, then a burst.
        meter.observe(wakeStart: 0, wakeEnd: 1 * ms)
        meter.observe(wakeStart: 3 * ms, wakeEnd: 4 * ms)
        meter.observe(wakeStart: 24 * ms, wakeEnd: 25 * ms)
        meter.observe(wakeStart: 135 * ms, wakeEnd: 140 * ms)
        meter.observe(wakeStart: 141 * ms, wakeEnd: 142 * ms)
        meter.observe(wakeStart: 172 * ms, wakeEnd: 173 * ms)
        XCTAssertEqual(meter.drain(), .init(count: 2, longestMilliseconds: 110))
        // A pause of seconds (the stream stopped, or the app was away) is not a silence.
        meter.observe(wakeStart: 9_000 * ms, wakeEnd: 9_001 * ms)
        XCTAssertEqual(meter.drain(), .init())

        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 20, networkSilences: 2, longestNetworkSilenceMs: 110))
        accumulator.record(StreamRuntimeSample(timestamp: 1, pingMs: 20, networkSilences: 1, longestNetworkSilenceMs: 45))
        let delivery = try XCTUnwrap(accumulator.finish()?.frameDelivery)
        XCTAssertEqual(delivery.networkSilences, 3)
        XCTAssertEqual(delivery.longestNetworkSilenceMs, 110, accuracy: 0.001)
        // A transport that cannot see its socket reports no reading at all, not zero.
        XCTAssertNil(steadyLatencyReport().frameDelivery?.networkSilences)
    }

    func testAReadThatComesLongAfterItsDatagramArrivedIsCountedAsLate() {
        var meter = NvstSocketSilenceMeter()
        let ms: UInt64 = 1_000_000
        meter.observe(wakeStart: 0, wakeEnd: 1 * ms, firstArrival: 0)
        // 110 ms between reads, but the datagram had arrived 2 ms in: the network was not quiet,
        // this device was late reading it.
        meter.observe(wakeStart: 111 * ms, wakeEnd: 112 * ms, firstArrival: 2 * ms)
        // 111 ms between reads and the datagram arrived just before the read: the network.
        meter.observe(wakeStart: 223 * ms, wakeEnd: 224 * ms, firstArrival: 222 * ms)
        // A read with no kernel time is still a silence, and says nothing about lateness.
        meter.observe(wakeStart: 300 * ms, wakeEnd: 301 * ms)
        XCTAssertEqual(meter.drain(), .init(count: 3, longestMilliseconds: 111, lateWakeUps: 1, longestLateMilliseconds: 109))
        XCTAssertEqual(meter.totals, .init(timedWakeUps: 3, lateWakeUps: 1, longestLateMilliseconds: 109))
        XCTAssertEqual(meter.totals.summary, "wake[timed=3 late=1 longestLate=109ms]")
        // The window starts over; the session totals do not.
        meter.observe(wakeStart: 302 * ms, wakeEnd: 303 * ms, firstArrival: 302 * ms)
        XCTAssertEqual(meter.drain(), .init())
        XCTAssertEqual(meter.totals.timedWakeUps, 4)
    }

    func testTheKernelArrivalTimeIsReadFromTheDatagramsControlData() throws {
        func message(level: Int32, type: Int32, value: UInt64) -> [UInt8] {
            var header = cmsghdr(cmsg_len: socklen_t(MemoryLayout<cmsghdr>.size + 8), cmsg_level: level, cmsg_type: type)
            var bytes = withUnsafeBytes(of: &header) { [UInt8]($0) }
            var value = value
            bytes += withUnsafeBytes(of: &value) { [UInt8]($0) }
            return bytes
        }
        var timebase = mach_timebase_info_data_t()
        mach_timebase_info(&timebase)
        let ticks: UInt64 = 24_000_000
        let expected = ticks * UInt64(timebase.numer) / UInt64(timebase.denom)
        // Behind another control message, as the kernel may add more than one.
        let control = message(level: SOL_SOCKET, type: SCM_CREDS, value: 7)
            + message(level: SOL_SOCKET, type: SCM_TIMESTAMP_MONOTONIC, value: ticks)
        XCTAssertEqual(control.withUnsafeBytes { NvstMjolnirReceiver.kernelArrivalNanoseconds(control: $0) }, expected)
        XCTAssertNil(message(level: SOL_SOCKET, type: SCM_CREDS, value: 7).withUnsafeBytes {
            NvstMjolnirReceiver.kernelArrivalNanoseconds(control: $0)
        })
        // A length that runs past the buffer is rejected rather than read.
        var truncated = message(level: SOL_SOCKET, type: SCM_TIMESTAMP_MONOTONIC, value: ticks)
        truncated.removeLast(4)
        XCTAssertNil(truncated.withUnsafeBytes { NvstMjolnirReceiver.kernelArrivalNanoseconds(control: $0) })
        XCTAssertNil([UInt8]().withUnsafeBytes { NvstMjolnirReceiver.kernelArrivalNanoseconds(control: $0) })
    }

    func testInterfacePacketsAreCountedPerSecondAndReachTheTimeline() throws {
        // Counters are 32-bit and wrap; an interface missing from either reading has no count.
        let activity = NetworkInterfaceActivity.between(
            ["en0": 1_000, "awdl0": UInt32.max - 9, "llw0": 5],
            ["en0": 4_200, "awdl0": 30])
        XCTAssertEqual(activity, NetworkInterfaceActivity(wifiPackets: 3_200, peerToPeerPackets: 40, lowLatencyLinkPackets: nil))
        // The device's own interfaces can be read; the simulator lists at least one of them.
        XCTAssertFalse(NetworkInterfaceActivity.readCounters().isEmpty)

        var timeline = SessionTimeline()
        timeline.record(StreamRuntimeSample(timestamp: 0, interfaces: activity), offsetSeconds: 0)
        var folded = SessionTimelineRow(StreamRuntimeSample(timestamp: 0, interfaces: activity), offsetSeconds: 0)
        folded.absorb(SessionTimelineRow(StreamRuntimeSample(timestamp: 1, interfaces: .init(wifiPackets: 800, peerToPeerPackets: 2)),
                                         offsetSeconds: 1))
        XCTAssertEqual(folded.wifiPackets, 4_000)
        XCTAssertEqual(folded.peerToPeerPackets, 42)
        XCTAssertNil(folded.lowLatencyLinkPackets)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(timeline)) as? [String: Any])
        let row = try XCTUnwrap((json["rows"] as? [[Int]])?.first)
        let columns = SessionTimelineRow.columns
        XCTAssertEqual(row.count, columns.count)
        XCTAssertEqual(row[columns.firstIndex(of: "wifiPackets")!], 3_200)
        XCTAssertEqual(row[columns.firstIndex(of: "peerToPeerPackets")!], 40)
        XCTAssertEqual(row[columns.firstIndex(of: "lowLatencyLinkPackets")!], -1)
        XCTAssertEqual(row[columns.firstIndex(of: "smoothingDelayMs")!], -1)
        var display = SessionTimelineRow(StreamRuntimeSample(
            timestamp: 0, shownCadence: NativeStreamFrameCadence(frames: 60, ticks: 120),
            lateFrames: 3, longestFrameLatenessMs: 9.6), offsetSeconds: 0)
        display.absorb(SessionTimelineRow(StreamRuntimeSample(
            timestamp: 1, shownCadence: NativeStreamFrameCadence(frames: 60, ticks: 61),
            lateFrames: 14, longestFrameLatenessMs: 12.2), offsetSeconds: 1))
        // The slowest second's refresh count, all late frames, the latest of them.
        XCTAssertEqual(display.displayTicks, 61)
        XCTAssertEqual(display.lateFrames, 17)
        XCTAssertEqual(display.longestFrameLatenessMs, 12)
        XCTAssertEqual(SessionTimelineRow.columns.suffix(4), ["displayTicks", "lateFrames", "longestFrameLatenessMs", "phase"])
        var smoothed = SessionTimelineRow(StreamRuntimeSample(timestamp: 0, smoothingDelayMs: 0), offsetSeconds: 0)
        smoothed.absorb(SessionTimelineRow(StreamRuntimeSample(timestamp: 1, smoothingDelayMs: 119), offsetSeconds: 1))
        XCTAssertEqual(smoothed.smoothingDelayMs, 119)
    }

    func testLateReadsReachTheSessionTimeline() throws {
        var timeline = SessionTimeline()
        timeline.record(StreamRuntimeSample(timestamp: 0, pingMs: 90, lateReceiveWakeUps: 2, longestLateReceiveWakeUpMs: 104.4),
                        offsetSeconds: 0)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(timeline)) as? [String: Any])
        let row = try XCTUnwrap((json["rows"] as? [[Int]])?.first)
        let columns = SessionTimelineRow.columns
        XCTAssertEqual(row.count, columns.count)
        XCTAssertEqual(row[columns.firstIndex(of: "lateReceiveWakeUps")!], 2)
        XCTAssertEqual(row[columns.firstIndex(of: "longestLateReceiveWakeUpMs")!], 104)
        XCTAssertEqual(columns.last, "phase")
    }

    func testLatencyAndRouteComeFromThePairTheStreamIsUsing() {
        func pair(rtt: Double, bytes: Int, nominated: Bool = true) -> [String: NSObject] {
            ["currentRoundTripTime": NSNumber(value: rtt), "bytesReceived": NSNumber(value: bytes),
             "nominated": NSNumber(value: nominated)]
        }
        let pairs = ["udp": pair(rtt: 0.025, bytes: 900_000_000), "tcp": pair(rtt: 0.095, bytes: 4_000)]
        func rtt(_ chosen: [String: NSObject]?) -> Double? { (chosen?["currentRoundTripTime"] as? NSNumber)?.doubleValue }

        // The transport names the pair in use, whatever else has succeeded alongside it.
        XCTAssertEqual(rtt(NativeStreamSelectedCandidatePair.choose(transportSelectedID: "udp", succeeded: pairs)), 0.025)
        XCTAssertEqual(rtt(NativeStreamSelectedCandidatePair.choose(transportSelectedID: "tcp", succeeded: pairs)), 0.095)
        // Without one, or with one that names an unknown pair, the pair carrying the media wins.
        XCTAssertEqual(rtt(NativeStreamSelectedCandidatePair.choose(transportSelectedID: nil, succeeded: pairs)), 0.025)
        XCTAssertEqual(rtt(NativeStreamSelectedCandidatePair.choose(transportSelectedID: "gone", succeeded: pairs)), 0.025)
        XCTAssertNil(NativeStreamSelectedCandidatePair.choose(transportSelectedID: "udp", succeeded: [:]))
    }

    func testSoftwareI420BridgeCopiesPaddedPlanesAndInterleavesChroma() throws {
        let bridge = NativeStreamFramePixelBufferBridge()
        for (width, height) in [(6, 4), (8, 6)] {
            let source = RTCMutableI420Buffer(width: Int32(width), height: Int32(height), strideY: Int32(width + 4), strideU: Int32(width / 2 + 3), strideV: Int32(width / 2 + 5))
            for row in 0..<height {
                for col in 0..<width { source.mutableDataY[row * Int(source.strideY) + col] = UInt8(32 + row * width + col) }
            }
            for row in 0..<(height / 2) {
                for col in 0..<(width / 2) {
                    source.mutableDataU[row * Int(source.strideU) + col] = UInt8(70 + row * width / 2 + col)
                    source.mutableDataV[row * Int(source.strideV) + col] = UInt8(150 + row * width / 2 + col)
                }
            }
            let frame = RTCVideoFrame(buffer: source, rotation: ._0, timeStampNs: 123)
            let output = try XCTUnwrap(bridge.pixelBuffer(for: frame))
            XCTAssertEqual(CVPixelBufferGetWidth(output), width)
            XCTAssertEqual(CVPixelBufferGetHeight(output), height)
            XCTAssertEqual(CVPixelBufferGetPixelFormatType(output), kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange)
            CVPixelBufferLockBaseAddress(output, .readOnly)
            let y = try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(output, 0)).assumingMemoryBound(to: UInt8.self)
            let uv = try XCTUnwrap(CVPixelBufferGetBaseAddressOfPlane(output, 1)).assumingMemoryBound(to: UInt8.self)
            for row in 0..<height {
                for col in 0..<width { XCTAssertEqual(y[row * CVPixelBufferGetBytesPerRowOfPlane(output, 0) + col], UInt8(32 + row * width + col)) }
            }
            for row in 0..<(height / 2) {
                for col in 0..<(width / 2) {
                    let offset = row * CVPixelBufferGetBytesPerRowOfPlane(output, 1) + col * 2
                    XCTAssertEqual(uv[offset], UInt8(70 + row * width / 2 + col))
                    XCTAssertEqual(uv[offset + 1], UInt8(150 + row * width / 2 + col))
                }
            }
            CVPixelBufferUnlockBaseAddress(output, .readOnly)
            let nativeFrame = RTCVideoFrame(buffer: RTCCVPixelBuffer(pixelBuffer: output), rotation: ._0, timeStampNs: 123)
            XCTAssertTrue(try XCTUnwrap(bridge.pixelBuffer(for: nativeFrame)) === output)
        }
    }

    func testAccountSnapshotRoundTripsSubscriptionStorageAndConnections() throws {
        let storage = StorageAddon(
            type: "STORAGE",
            sizeGb: 200,
            usedGb: 75,
            regionName: "Malaysia",
            regionCode: "MY-KUL",
            status: "OK",
            subType: "PERMANENT_STORAGE",
            autoPayEnabled: true
        )
        let snapshot = CachedAccountSnapshot(
            schemaVersion: 1,
            cachedAt: 123,
            membershipTier: "ULTIMATE",
            subscription: SubscriptionSnapshot(
                membershipTier: "ULTIMATE",
                subscriptionType: "PAID",
                subscriptionSubType: "UNLIMITED",
                isGamePlayAllowed: true,
                isUnlimited: true,
                remainingHours: 80,
                totalHours: 100,
                storageAddon: storage
            ),
            accountConnectors: [
                AccountConnector(
                    store: "STEAM",
                    label: "Steam",
                    supported: true,
                    required: false,
                    userDisplayName: "Player",
                    userIdentifier: "steam-user",
                    expiresInSeconds: nil,
                    syncedGameCount: 40,
                    syncState: "DONE",
                    syncDate: nil
                )
            ],
            availableRegions: [StreamRegion(name: "Malaysia", url: "https://my.example/")],
            vpcId: "MY-YES"
        )

        let decoded = try JSONDecoder().decode(
            CachedAccountSnapshot.self,
            from: JSONEncoder().encode(snapshot)
        )

        XCTAssertEqual(decoded, snapshot)
        XCTAssertEqual(decoded.subscription?.storageAddon?.usedGb, 75)
        XCTAssertEqual(decoded.accountConnectors.first?.store, "STEAM")
    }

    func testAccountErrorsPreferParsedServerMessageOverRawJSON() {
        let error = NSError(
            domain: "OpenNOW.Auth",
            code: 401,
            userInfo: [
                NSLocalizedDescriptionKey: #"{"errors":[{"errorMessage":"This saved account needs a fresh sign-in."}]}"#
            ]
        )

        XCTAssertEqual(
            OpenNOWErrorPresenter.message(for: error, fallback: "Sign-in failed."),
            "This saved account needs a fresh sign-in."
        )
    }

    func testAccountErrorsHumanizeGFNStatusCodes() {
        let error = NSError(
            domain: "OpenNOW.Account",
            code: 1,
            userInfo: [NSLocalizedDescriptionKey: #"{"requestStatus":{"statusDescription":"AUTHENTICATION_REQUIRED_STATUS"}}"#]
        )

        XCTAssertEqual(
            OpenNOWErrorPresenter.message(for: error, fallback: "Refresh failed."),
            "Authentication Required"
        )
    }

    func testAccountTimeoutErrorIsActionable() {
        let error = NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut)

        XCTAssertEqual(
            OpenNOWErrorPresenter.message(for: error, fallback: "Refresh failed."),
            "The request timed out. Check your connection and try again."
        )
    }

    func testRemoteOfferPreservesPublicCandidateEvenWhenAllocationAdvertises443() {
        let offer = remoteOffer(address: "203.0.113.10", port: 47998)
        XCTAssertEqual(NativeStreamSDP.prepareRemoteOffer(offer, serverIP: "203.0.113.20",
            mediaIP: "203.0.113.20", mediaPort: 443), offer)
    }

    func testRemoteOfferRepairsOnlyUnroutableAddressesWithMediaMetadata() {
        for address in ["0.0.0.0", "10.0.175.4", "172.16.1.2", "192.168.1.2", "100.96.10.4", "169.254.1.2", "127.0.0.1", "224.0.0.1"] {
            let offer = remoteOffer(address: address, port: 47998)
            let prepared = NativeStreamSDP.prepareRemoteOffer(offer, serverIP: "203.0.113.20",
                mediaIP: "203.0.113.21", mediaPort: 19353)
            XCTAssertTrue(prepared.contains("c=IN IP4 203.0.113.21"), address)
            XCTAssertTrue(prepared.contains("a=candidate:1 1 udp 2122260223 203.0.113.21 19353 typ host"), address)
        }
    }

    func testRemoteOfferWithoutMediaMetadataOnlyRepairsPlaceholderAndPreservesPort() {
        for address in ["10.0.175.4", "100.96.10.4", "203.0.113.10", "2001:db8::1", "10.0.invalid.1.2"] {
            let offer = remoteOffer(address: address, port: 47998)
            XCTAssertEqual(NativeStreamSDP.prepareRemoteOffer(offer, serverIP: "203.0.113.20",
                mediaIP: nil, mediaPort: 0), offer)
        }
        let prepared = NativeStreamSDP.prepareRemoteOffer(remoteOffer(address: "0.0.0.0", port: 47998),
            serverIP: "203.0.113.20", mediaIP: nil, mediaPort: 0)
        XCTAssertTrue(prepared.contains("a=candidate:1 1 udp 2122260223 203.0.113.20 47998 typ host"))
    }

    func testRemoteOfferPreservesExplicitDNSAndIPv6MediaEndpoints() {
        for (mediaIP, expectedHost, family) in [
            ("media.example", "media.example", "IP4"),
            ("2001:db8::10", "2001:db8::10", "IP6"),
            ("[2001:db8::10]", "2001:db8::10", "IP6")
        ] {
            for serverIP in ["203.0.113.20", "signaling.example"] {
                for address in ["0.0.0.0", "10.0.175.4"] {
                    let prepared = NativeStreamSDP.prepareRemoteOffer(remoteOffer(address: address, port: 47998),
                        serverIP: serverIP, mediaIP: mediaIP, mediaPort: 19353)
                    XCTAssertTrue(prepared.contains("c=IN \(family) \(expectedHost)"))
                    XCTAssertTrue(prepared.contains("a=candidate:1 1 udp 2122260223 \(expectedHost) 19353 typ host"))
                    XCTAssertFalse(prepared.contains("203.0.113.20 19353"))
                }
            }
        }
    }

    func testRemoteOfferDoesNotBorrowMediaPortWithoutUsableMediaHost() {
        for mediaIP: String? in [nil, "", "0.0.0.0", "::", "bad host"] {
            let prepared = NativeStreamSDP.prepareRemoteOffer(remoteOffer(address: "0.0.0.0", port: 47998),
                serverIP: "203.0.113.20", mediaIP: mediaIP, mediaPort: 19353)
            XCTAssertTrue(prepared.contains("a=candidate:1 1 udp 2122260223 203.0.113.20 47998 typ host"))
            XCTAssertFalse(prepared.contains("203.0.113.20 19353"))
        }
    }

    func testRemoteOfferKeepsLineEndingsAndUnknownAddresses() {
        for ending in ["\n", "\r\n"] {
            let offer = "v=0\(ending)a=candidate:1 1 udp 2122260223 203.0.113.10 47998 typ srflx\(ending)a=candidate:2 1 udp 2122260223 2001:db8::1 47999 typ host\(ending)a=candidate:3 1 udp 2122260223 10.0.invalid.1.2 48000 typ host\(ending)"
            XCTAssertEqual(NativeStreamSDP.prepareRemoteOffer(offer, serverIP: "203.0.113.20",
                mediaIP: "203.0.113.21", mediaPort: 443), offer)
        }
    }

    func testRemoteIceWaitsForDescriptionAndPreservesServerCandidates() {
        var buffer = NativeStreamRemoteIceBuffer()
        let candidates = [
            RTCIceCandidate(sdp: "candidate:1 1 udp 2122260223 203.0.113.10 47998 typ host", sdpMLineIndex: 0, sdpMid: "0"),
            RTCIceCandidate(sdp: "candidate:2 1 udp 2122260223 203.0.113.11 49003 typ srflx raddr 10.0.0.1 rport 47998", sdpMLineIndex: 1, sdpMid: nil),
            RTCIceCandidate(sdp: "candidate:3 1 tcp 2122260223 203.0.113.12 8443 typ relay tcptype passive", sdpMLineIndex: 2, sdpMid: "data")
        ]
        for candidate in candidates { XCTAssertTrue(buffer.receive(candidate).isEmpty) }
        XCTAssertEqual(buffer.pending.count, 3)
        let flushed = buffer.remoteDescriptionWasSet()
        XCTAssertEqual(flushed.map(\.sdp), candidates.map(\.sdp))
        XCTAssertEqual(flushed.map(\.sdpMid), candidates.map(\.sdpMid))
        XCTAssertEqual(flushed.map(\.sdpMLineIndex), candidates.map(\.sdpMLineIndex))
        XCTAssertTrue(buffer.pending.isEmpty)
        XCTAssertTrue(buffer.remoteDescriptionWasSet().isEmpty)
        XCTAssertEqual(buffer.receive(candidates[0]).map(\.sdp), [candidates[0].sdp])
    }

    func testRemoteIceBufferBoundsPendingCandidatesAndResetClearsReadiness() {
        var buffer = NativeStreamRemoteIceBuffer()
        for index in 0..<125 {
            XCTAssertTrue(buffer.receive(RTCIceCandidate(
                sdp: "candidate:\(index) 1 udp 2122260223 203.0.113.10 47998 typ host",
                sdpMLineIndex: 0, sdpMid: "0")).isEmpty)
        }
        XCTAssertEqual(buffer.pending.count, 120)
        XCTAssertEqual(buffer.droppedCandidates, 5)
        let flushed = buffer.remoteDescriptionWasSet()
        XCTAssertTrue(flushed.first?.sdp.hasPrefix("candidate:5 ") == true)
        XCTAssertTrue(flushed.last?.sdp.hasPrefix("candidate:124 ") == true)
        buffer = NativeStreamRemoteIceBuffer()
        XCTAssertEqual(buffer.droppedCandidates, 0)
        XCTAssertTrue(buffer.pending.isEmpty)
        XCTAssertTrue(buffer.receive(flushed[0]).isEmpty)
        XCTAssertEqual(buffer.remoteDescriptionWasSet().count, 1)
    }

    func testPlaceholderSDPEndpointsUseSignalingEndpointWithoutMediaMetadata() {
        let offer = remoteOffer(address: "0.0.0.0", port: 47_998)

        let fixed = NativeStreamSDP.fixServerIP(
            in: offer,
            serverIP: "66-22-131-132.cloudmatchbeta.nvidiagrid.net"
        )

        XCTAssertTrue(fixed.contains("c=IN IP4 0.0.0.0"))
        XCTAssertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 66.22.131.132 47998 typ host"))
    }

    func testPrivateSDPEndpointsUseCloudMatchMediaEndpoint() {
        let offer = remoteOffer(address: "10.0.175.0", port: 47_998)

        let fixed = NativeStreamSDP.fixServerEndpoint(
            in: offer,
            serverIP: "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaIP: "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaPort: 14_317
        )

        XCTAssertTrue(fixed.contains("c=IN IP4 10.0.175.0"))
        XCTAssertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183-78-14-231.yes.geforcenow.nvidiagrid.net 14317 typ host"))
    }

    func testPrivateSDPEndpointsStayAdvertisedWithoutMediaMetadata() {
        let offer = remoteOffer(address: "10.0.175.0", port: 47_998)

        let fixed = NativeStreamSDP.fixServerIP(
            in: offer,
            serverIP: "183-78-14-231.yes.geforcenow.nvidiagrid.net"
        )

        XCTAssertEqual(fixed, offer)
    }

    func testCarrierGradeNATSDPEndpointsUseCloudMatchMediaEndpoint() {
        let offer = remoteOffer(address: "100.96.10.4", port: 47_998)

        let fixed = NativeStreamSDP.fixServerEndpoint(
            in: offer,
            serverIP: "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaIP: "183.78.14.231",
            mediaPort: 19_353
        )

        XCTAssertTrue(fixed.contains("c=IN IP4 100.96.10.4"))
        XCTAssertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183.78.14.231 19353 typ host"))
    }

    func testPublicSDPEndpointsUseExplicitCloudMatchMediaEndpoint() {
        let offer = remoteOffer(address: "203.0.113.10", port: 47_998)

        let fixed = NativeStreamSDP.fixServerEndpoint(
            in: offer,
            serverIP: "183-78-14-231.yes.geforcenow.nvidiagrid.net",
            mediaIP: "183.78.14.231",
            mediaPort: 19_353
        )

        XCTAssertTrue(fixed.contains("c=IN IP4 203.0.113.10"))
        XCTAssertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183.78.14.231 19353 typ host"))
    }

    func testTrickledRemoteCandidateUsesCloudMatchMediaEndpoint() {
        let candidate = "candidate:2 1 udp 2122260223 100.96.10.4 47998 typ host generation 0"

        let fixed = NativeStreamSDP.rewriteIceCandidateEndpoint(
            candidate,
            mediaIP: "183.78.14.231",
            mediaPort: 19_353
        )

        XCTAssertEqual(
            fixed,
            "candidate:2 1 udp 2122260223 183.78.14.231 19353 typ host generation 0"
        )
    }

    func testExplicitMediaEndpointDoesNotDependOnSignalingHostnameShape() {
        let offer = remoteOffer(address: "100.96.10.4", port: 47_998)

        let fixed = NativeStreamSDP.fixServerEndpoint(
            in: offer,
            serverIP: "npa-yes-kul-01.yes.geforcenow.nvidiagrid.net",
            mediaIP: "183.78.14.231",
            mediaPort: 19_353
        )

        XCTAssertTrue(fixed.contains("a=candidate:1 1 udp 2122260223 183.78.14.231 19353 typ host"))
    }

    func testAndroidInputHandshakeIsAppliedAndPrimesReliableChannel() {
        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink

        XCTAssertEqual(bridge.handleServerHandshake(Data([0x0e, 0x02, 0x03, 0x00])), 3)
        XCTAssertGreaterThanOrEqual(sink.reliablePackets.count, 2)
        XCTAssertEqual(sink.reliablePackets.first, Data([0x02, 0x00, 0x00, 0x00]))

        let packetCount = sink.reliablePackets.count
        XCTAssertNil(bridge.handleServerHandshake(Data([0xff, 0x00])))
        XCTAssertEqual(sink.reliablePackets.count, packetCount)
    }

    func testPointerMovementIsSentAtOnceAndOnlyMergedWhenItComesFasterThanTheSendInterval() {
        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        func travel() -> [Int] {
            sink.partiallyReliablePackets.map { packet in
                let move = packet.suffix(22)
                return Int(Int16(bitPattern: UInt16(move[move.startIndex + 4]) << 8 | UInt16(move[move.startIndex + 5])))
            }
        }
        func wait(_ seconds: TimeInterval) {
            let elapsed = expectation(description: "waited")
            DispatchQueue.main.asyncAfter(deadline: .now() + seconds) { elapsed.fulfill() }
            self.wait(for: [elapsed], timeout: seconds + 5)
        }

        // The first movement leaves in the same call, not after a fixed delay.
        bridge.sendTouchMouseMove(dx: 10, dy: 0)
        let first = travel()
        guard first.count == 1, first[0] > 0 else { return XCTFail("nothing was sent at once: \(first)") }
        let perMove = first[0]

        // Two more right behind it wait for the interval and leave as one packet.
        bridge.sendTouchMouseMove(dx: 10, dy: 0)
        bridge.sendTouchMouseMove(dx: 10, dy: 0)
        let whileWaiting = travel().count
        wait(0.05)
        XCTAssertEqual(whileWaiting, 1)
        XCTAssertEqual(travel().count, 2)
        XCTAssertEqual(Double(travel().last ?? 0), Double(perMove * 2), accuracy: 2)

        // After a pause the next one is immediate again.
        bridge.sendTouchMouseMove(dx: 10, dy: 0)
        XCTAssertEqual(travel().count, 3)

        // Movement of less than one count at a time adds up instead of rounding away.
        wait(0.02)
        let before = travel().reduce(0, +)
        for _ in 0..<20 {
            bridge.sendTouchMouseMove(dx: 0.2, dy: 0)
            wait(NativeStreamInputBridge.mouseSendInterval * 2)
        }
        XCTAssertEqual(Double(travel().reduce(0, +) - before), Double(perMove) * 0.4, accuracy: 1)
    }

    func testHapticsAvailabilityIsReadvertisedAfterAndroidParityInterval() {
        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink

        bridge.advertiseHaptics(force: true, now: 100)
        bridge.advertiseHaptics(now: 104.9)
        XCTAssertEqual(sink.reliablePackets.count, 1)

        bridge.advertiseHaptics(now: 105)
        XCTAssertEqual(sink.reliablePackets.count, 2)
    }

    private func remoteOffer(address: String, port: Int) -> String {
        """
        v=0
        c=IN IP4 \(address)
        m=video \(port) UDP/TLS/RTP/SAVPF 96
        a=candidate:1 1 udp 2122260223 \(address) \(port) typ host generation 0
        a=rtpmap:96 H264/90000
        """
    }

    func testFixedFPSRequestDisablesHostDynamicFrameControlWithoutChangingHDR() {
        for fps in [60, 120, 240] {
            for codec in [NativeStreamVideoCodec.av1, .h265] {
                var settings = AppSettings.default
                settings.preferredFPS = fps
                settings.preferredResolution = "3840x2160"
                settings.hdrEnabled = true
                settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
                let profile = StreamVideoProfile(width: 3840, height: 2160, fps: fps, maxBitrateKbps: 100_000)
                let offer = "a=vqos.resControl.enable:1\na=vqos.resControl.dfc.adjustResAndFps:1\na=vqos.resControl.dfc.maxResLevels:5\n"
                let sdp = NativeStreamSDP.buildNvstSDP(offerSDP: offer, localAnswerSDP: "",
                    profile: profile, settings: settings, codec: codec)
                XCTAssertTrue(sdp.contains("a=vqos.dfc.enable:0\n"))
                XCTAssertFalse(sdp.contains("a=vqos.dfc.enable:1\n"))
                for key in ["vqos.resControl.enable", "vqos.resControl.dfc.adjustResAndFps", "vqos.resControl.dfc.maxResLevels"] {
                    XCTAssertTrue(sdp.contains("a=\(key):0\n"))
                    XCTAssertEqual(sdp.components(separatedBy: "a=\(key):").count - 1, 1)
                }
                XCTAssertFalse(sdp.contains("a=vqos.dfc.decodeFpsAdjPercent:"))
                XCTAssertTrue(sdp.contains("a=video.maxFPS:\(fps)\n"))
                XCTAssertTrue(sdp.contains("a=video.bitDepth:10\n"))
                XCTAssertTrue(sdp.contains("a=video.dynamicRangeMode:1\n"))
                XCTAssertTrue(sdp.contains("a=video.clientViewportWd:3840\n"))
            }
        }
    }

    @MainActor
    func testInStreamQualityChangeIsSavedWithoutTouchingAllocationSettings() {
        let defaults = UserDefaults.standard
        let keys = ["OpenNOW.iOS.settings", "OpenNOW.iOS.activeSession", "OpenNOW.iOS.activeStreamSettings"]
        let previous = keys.map { defaults.object(forKey: $0) }
        keys.forEach { defaults.removeObject(forKey: $0) }
        defer {
            for (key, value) in zip(keys, previous) {
                if let value { defaults.set(value, forKey: key) } else { defaults.removeObject(forKey: key) }
            }
        }
        let store = OpenNOWStore()
        store.settings.maxBitrateMbps = 50
        store.settings.preferredCodec = "H265"
        store.settings.preferredFPS = 60
        store.settings.preferredResolution = "1920x1080"
        var live = store.settings
        live.maxBitrateMbps = 20
        live.preferredCodec = "AV1"
        live.mouseAcceleration = 2
        live.preferredFPS = 30
        live.preferredResolution = "1280x720"

        store.applyStreamerSettings(live)

        XCTAssertEqual(store.settings.maxBitrateMbps, 20)
        XCTAssertEqual(store.settings.preferredCodec, "AV1")
        XCTAssertEqual(store.settings.streamPreset, .custom)
        XCTAssertEqual(store.settings.mouseAcceleration, 2)
        XCTAssertEqual(store.settings.preferredFPS, 60)
        XCTAssertEqual(store.settings.preferredResolution, "1920x1080")

        // The stream never became stable with the new values: Retry or Exit puts them back.
        store.rollBackUnconfirmedInStreamQualityChange()
        XCTAssertEqual(store.settings.maxBitrateMbps, 50)
        XCTAssertEqual(store.settings.preferredCodec, "H265")
        XCTAssertEqual(store.settings.mouseAcceleration, 2)

        // Once the new stream is stable the change stands and there is nothing to restore.
        store.applyStreamerSettings(live)
        store.confirmInStreamQualityChange()
        store.rollBackUnconfirmedInStreamQualityChange()
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)
        XCTAssertEqual(store.settings.preferredCodec, "AV1")
    }

    func testAllocationSignatureIgnoresPerConnectionBitrateAndCodec() {
        var settings = AppSettings.default
        settings.preferredCodec = "H265"
        settings.maxBitrateMbps = 75
        let original = StreamSettingsResolver.sessionSignature(for: settings)

        var retuned = settings
        retuned.preferredCodec = "AV1"
        retuned.maxBitrateMbps = 20
        let changed = StreamSettingsResolver.sessionSignature(for: retuned)
        XCTAssertNotEqual(original, changed)
        XCTAssertEqual(
            StreamSettingsResolver.allocationSignature(original),
            StreamSettingsResolver.allocationSignature(changed)
        )

        var otherFrameRate = settings
        otherFrameRate.preferredFPS = settings.preferredFPS == 30 ? 60 : 30
        XCTAssertNotEqual(
            StreamSettingsResolver.allocationSignature(original),
            StreamSettingsResolver.allocationSignature(StreamSettingsResolver.sessionSignature(for: otherFrameRate))
        )

        // The native receiver negotiates both in its own handshake, so the same holds there,
        // while the connection type itself still identifies a different allocation.
        settings.experimentalNativeNVSTEnabled = true
        retuned.experimentalNativeNVSTEnabled = true
        let native = StreamSettingsResolver.sessionSignature(for: settings)
        XCTAssertEqual(
            StreamSettingsResolver.allocationSignature(native),
            StreamSettingsResolver.allocationSignature(StreamSettingsResolver.sessionSignature(for: retuned))
        )
        XCTAssertNotEqual(
            StreamSettingsResolver.allocationSignature(native),
            StreamSettingsResolver.allocationSignature(original)
        )
    }

    func testNvstRequestUsesDesktopBitrateRangeAndAndroidPacingContract() {
        var settings = AppSettings.default
        settings.preferredCodec = "H264"
        let profile = StreamVideoProfile(width: 1_280, height: 720, fps: 60, maxBitrateKbps: 13_000)
        let nvst = NativeStreamSDP.buildNvstSDP(
            offerSDP: "a=ri.partialReliableThresholdMs:30",
            localAnswerSDP: "a=ice-ufrag:u\na=ice-pwd:p\na=fingerprint:sha-256 AA:BB",
            profile: profile,
            settings: settings,
            codec: .h264
        )

        XCTAssertTrue(nvst.contains("a=vqos.adjustStreamingFpsDuringOutOfFocus:0"))
        XCTAssertTrue(nvst.contains("a=packetPacing.numGroups:5"))
        XCTAssertTrue(nvst.contains("a=video.initialBitrateKbps:5000"))
        XCTAssertTrue(nvst.contains("a=video.initialPeakBitrateKbps:5000"))
        XCTAssertTrue(nvst.contains("a=vqos.bw.minimumBitrateKbps:5000"))
        XCTAssertTrue(nvst.contains("a=vqos.bw.maximumBitrateKbps:13000"))

        // The floor stays fixed as the ceiling rises, so the host can still back off.
        let highBitrate = NativeStreamSDP.buildNvstSDP(
            offerSDP: "a=ri.partialReliableThresholdMs:30",
            localAnswerSDP: "a=ice-ufrag:u\na=ice-pwd:p\na=fingerprint:sha-256 AA:BB",
            profile: StreamVideoProfile(width: 3_840, height: 2_160, fps: 60, maxBitrateKbps: 75_000),
            settings: settings,
            codec: .h264
        )
        XCTAssertTrue(highBitrate.contains("a=vqos.bw.minimumBitrateKbps:5000\n"))
        XCTAssertTrue(highBitrate.contains("a=video.initialBitrateKbps:18750\n"))
        XCTAssertTrue(highBitrate.contains("a=video.initialPeakBitrateKbps:18750\n"))
        XCTAssertTrue(highBitrate.contains("a=vqos.bw.maximumBitrateKbps:75000\n"))
        XCTAssertFalse(nvst.contains("a=vqos.drc.minRequiredBitrateCheckEnabled"))
        XCTAssertFalse(nvst.contains("a=vqos.bllFec.enable"))
    }

    func testFourByThreeOffersHighResolutionsForTheMembershipsThatAllowThem() {
        let options = StreamSettingsResolver.resolutionOptions(for: "4:3").map(\.value)
        XCTAssertEqual(options, ["Auto", "1024x768", "1112x834", "1600x1200", "1920x1440", "2048x1536", "2880x2160"])
        func available(_ value: String, _ tier: String) -> Bool {
            StreamSettingsResolver.isResolutionAvailable(
                try! XCTUnwrap(StreamSettingsResolver.resolutionChoice(value: value, aspectRatio: "4:3")), membershipTier: tier)
        }
        XCTAssertTrue(available("1600x1200", "FREE"))
        XCTAssertFalse(available("2048x1536", "FREE"))
        XCTAssertTrue(available("2048x1536", "PERFORMANCE"))
        XCTAssertFalse(available("2880x2160", "PERFORMANCE"))
        XCTAssertTrue(available("2880x2160", "ULTIMATE"))
        // A 4:3 pick a membership cannot have comes down to the best one it can.
        XCTAssertEqual(StreamSettingsResolver.normalizedResolution("2880x2160", aspectRatio: "4:3", maxPlan: .priority), "2048x1536")
        XCTAssertEqual(StreamSettingsResolver.normalizedResolution("2048x1536", aspectRatio: "4:3", maxPlan: .free), "1600x1200")
        // The high preset on 4:3 now reaches the 1440 class, as it does on 16:9.
        var base = AppSettings.default
        base.preferredAspectRatio = "4:3"
        let high = StreamSettingsResolver.settings(base, applying: .high, membershipTier: "PERFORMANCE")
        XCTAssertEqual(high.preferredResolution, "2048x1536")
        // The chosen size is what the session request asks the server for.
        var ultimatePick = AppSettings.default
        ultimatePick.preferredAspectRatio = "4:3"
        ultimatePick.preferredResolution = "2880x2160"
        let requested = StreamSettingsResolver.profile(
            for: ultimatePick, nativeBounds: CGRect(x: 0, y: 0, width: 2064, height: 2752),
            nativeScale: 2, userInterfaceIdiom: .pad, membershipTier: "ULTIMATE")
        XCTAssertEqual(requested.width, 2880)
        XCTAssertEqual(requested.height, 2160)
    }

    func testStreamPresetsMatchAndroidValuesAndRespectAppleTierFPSCaps() {
        var base = AppSettings.default
        base.preferredAspectRatio = "16:9"

        let low = StreamSettingsResolver.settings(base, applying: .lowDataSaver, membershipTier: "FREE")
        XCTAssertEqual(low.streamPreset, .lowDataSaver)
        XCTAssertEqual(low.preferredResolution, "1366x768")
        XCTAssertEqual(low.preferredFPS, 30)
        XCTAssertEqual(low.maxBitrateMbps, 12)
        XCTAssertEqual(low.preferredQuality, "Data Saver")

        let medium = StreamSettingsResolver.settings(base, applying: .medium, membershipTier: "PERFORMANCE")
        XCTAssertEqual(medium.streamPreset, .medium)
        XCTAssertEqual(medium.preferredResolution, "1920x1080")
        XCTAssertEqual(medium.preferredFPS, 60)
        XCTAssertEqual(medium.maxBitrateMbps, 35)
        XCTAssertEqual(medium.preferredQuality, "Balanced")

        let freeHigh = StreamSettingsResolver.settings(base, applying: .high, membershipTier: "FREE")
        XCTAssertEqual(freeHigh.preferredResolution, "1920x1080")
        XCTAssertEqual(freeHigh.preferredFPS, 60)

        let ultimateHigh = StreamSettingsResolver.settings(base, applying: .high, membershipTier: "ULTIMATE")
        XCTAssertEqual(ultimateHigh.streamPreset, .high)
        XCTAssertEqual(ultimateHigh.preferredResolution, "2560x1440")
        XCTAssertEqual(ultimateHigh.preferredFPS, 120)
        XCTAssertEqual(ultimateHigh.maxBitrateMbps, 75)
        XCTAssertEqual(ultimateHigh.preferredQuality, "Quality")

        var excessiveFPS = base
        excessiveFPS.preferredResolution = "1920x1080"
        excessiveFPS.preferredFPS = 360
        let cappedProfile = deterministicProfile(for: excessiveFPS, membershipTier: "ULTIMATE")
        XCTAssertEqual(cappedProfile.fps, 120)
    }

    func testStreamerViewEffectiveProfileHonorsMembershipTierAndProMotionFPS() {
        let game = Self.makeGame(title: "Cyberpunk 2077", controls: [])
        let session = Self.makeActiveSession(game: game, status: 3)
        var settings = AppSettings.default
        settings.preferredFPS = 120
        settings.preferredResolution = "2560x1080"
        settings.preferredAspectRatio = "21:9"

        let ultimateProfile = NativeStreamCoordinator.effectiveProfile(for: session, settings: settings, membershipTier: "ULTIMATE")
        XCTAssertEqual(ultimateProfile.fps, 120)
        XCTAssertEqual(ultimateProfile.width, 2560)
        XCTAssertEqual(ultimateProfile.height, 1080)

        let freeProfile = NativeStreamCoordinator.effectiveProfile(for: session, settings: settings, membershipTier: "FREE")
        XCTAssertEqual(freeProfile.fps, 60)
    }

    func testTwentyByNineResolutionCatalogIncludesEveryAndroidChoice() {
        let choices = StreamSettingsResolver.choices(forAspectRatio: "20:9")
        XCTAssertEqual(
            choices.map(\.value),
            ["1600x720", "2400x1080", "3200x1440", "4800x2160"]
        )
        XCTAssertEqual(
            choices.map(\.requiredPlan),
            [.free, .priority, .priority, .ultimate]
        )
    }

    func testArbitraryCustomResolutionIsPreservedWithinTierAndRejectedAboveTier() {
        XCTAssertTrue(
            StreamSettingsResolver.customResolutionIsAvailable(
                width: 1_800,
                height: 1_000,
                membershipTier: "FREE"
            )
        )

        var withinTier = AppSettings.default
        withinTier.preferredAspectRatio = "16:9"
        withinTier.preferredResolution = "1800x1000"
        let preserved = deterministicProfile(for: withinTier, membershipTier: "FREE")
        XCTAssertEqual(preserved.resolutionString, "1800x1000")

        XCTAssertFalse(
            StreamSettingsResolver.customResolutionIsAvailable(
                width: 2_200,
                height: 1_200,
                membershipTier: "FREE"
            )
        )

        var aboveTier = withinTier
        aboveTier.preferredResolution = "2200x1200"
        let rejected = deterministicProfile(for: aboveTier, membershipTier: "FREE")
        XCTAssertEqual(rejected.resolutionString, "1920x1080")
    }

    func testLegacySettingsDecodeWithSafeDefaultsAndMigration() throws {
        let legacyJSON = Data(
            """
            {
              "preferredRegion": "US East",
              "preferredResolution": "1920x1080",
              "preferredFPS": 60,
              "preferredQuality": "Balanced",
              "preferredCodec": "Auto",
              "maxBitrateMbps": 0,
              "keyboardLayout": "en-US",
              "gameLanguage": "en_US",
              "enableL4S": false,
              "enableCloudGsync": true,
              "keepMicEnabled": false,
              "showStatsOverlay": true,
              "hideServerSelector": false,
              "queueLiveActivitiesEnabled": true,
              "selectedProviderIdpId": "legacy-provider",
              "fortnitePrefersNativeTouch": true,
              "favoriteGameIds": ["game-1"]
            }
            """.utf8
        )

        let settings = try JSONDecoder().decode(AppSettings.self, from: legacyJSON)

        XCTAssertEqual(settings.preferredRegion, "")
        XCTAssertEqual(settings.preferredAspectRatio, "16:9")
        XCTAssertEqual(settings.streamPreset, .custom)
        XCTAssertFalse(settings.sessionProxyEnabled)
        XCTAssertEqual(settings.sessionProxyUrl, "")
        XCTAssertFalse(settings.streamSharpeningEnabled)
        XCTAssertEqual(settings.streamSharpeningAmount, 0.25)
        XCTAssertEqual(settings.mouseSensitivity, 1)
        XCTAssertEqual(settings.mouseAcceleration, 1)
        XCTAssertTrue(settings.fingerMouseEnabled)
        XCTAssertTrue(settings.phoneRumbleFallback)
        XCTAssertEqual(settings.launchPage, .store)
        XCTAssertEqual(settings.posterSizeScale, 1)
        XCTAssertTrue(settings.compactGameCards)
        XCTAssertTrue(settings.showGameStoreLabels)
        XCTAssertTrue(settings.sessionCounterEnabled)
        XCTAssertFalse(settings.nerdMode)
        XCTAssertEqual(settings.background, .art)
        XCTAssertNil(settings.catalogWallpaperFilename)
        XCTAssertFalse(settings.streamTutorialCompleted)
        XCTAssertFalse(settings.controllerTouchPromptDismissed)
        XCTAssertFalse(settings.showSessionReportAfterStream)
        XCTAssertEqual(settings.sessionReportDefaultVersion, 1)
        XCTAssertFalse(settings.streamKeyboardClearConfirmationDisabled)
        XCTAssertEqual(settings.streamerPreferences, .default)
        XCTAssertEqual(settings.defaultGameVariantIds, [:])
        XCTAssertEqual(settings.favoriteGameIds, ["game-1"])

        let roundTrip = try JSONDecoder().decode(
            AppSettings.self,
            from: JSONEncoder().encode(settings)
        )
        XCTAssertEqual(roundTrip, settings)
        let migratedJSON = try XCTUnwrap(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(settings)) as? [String: Any]
        )
        XCTAssertNil(migratedJSON["enableCloudGsync"])
    }

    func testSafeVideoFallbackCapsExpensiveAndUnsupportedSettings() {
        var settings = AppSettings.default
        settings.preferredAspectRatio = "16:9"
        settings.preferredResolution = "5120x2880"
        settings.preferredFPS = 120
        settings.maxBitrateMbps = 100
        settings.preferredCodec = "AV1"
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.hdrEnabled = true

        let fallback = settings.safeVideoFallback()

        XCTAssertEqual(fallback.preferredResolution, "1920x1080")
        XCTAssertEqual(fallback.preferredAspectRatio, "16:9")
        XCTAssertEqual(fallback.preferredFPS, 60)
        XCTAssertEqual(fallback.maxBitrateMbps, 75)
        XCTAssertEqual(fallback.preferredCodec, "H264")
        XCTAssertEqual(fallback.preferredColorQuality, StreamColorQuality.eightBit420.rawValue)
        XCTAssertFalse(fallback.hdrEnabled)
    }

    func testExplicitUnsupportedCodecDoesNotRewriteSelectedProfile() {
        var settings = AppSettings.default
        settings.preferredResolution = "3840x2160"
        settings.preferredFPS = 120
        settings.maxBitrateMbps = 100
        settings.preferredCodec = "AV1"
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.hdrEnabled = true

        let report = NativeStreamCodecReport(capabilities: [
            NativeStreamCodecCapability(
                codec: .av1,
                videoToolboxHardwareDecode: false,
                webRTCSupported: true,
                webRTCProfileSummary: []
            ),
            NativeStreamCodecCapability(
                codec: .h264,
                videoToolboxHardwareDecode: true,
                webRTCSupported: true,
                webRTCProfileSummary: []
            )
        ])
        let resolved = NativeStreamLaunchSettingsResolver.resolve(settings, codecReport: report)

        XCTAssertEqual(resolved.selectedCodec, .av1)
        XCTAssertEqual(resolved.settings.preferredCodec, "AV1")
        XCTAssertEqual(resolved.settings.preferredResolution, "3840x2160")
        XCTAssertEqual(resolved.settings.preferredFPS, 120)
        XCTAssertEqual(resolved.settings.maxBitrateMbps, 100)
        XCTAssertEqual(resolved.settings.preferredColorQuality, StreamColorQuality.tenBit444.rawValue)
        XCTAssertTrue(resolved.settings.hdrEnabled)
    }

    func testCloudGameDecodesLegacyCachedPayloadWithoutNewCatalogFields() throws {
        let legacyJSON = Data(
            """
            {
              "id": "legacy-game",
              "title": "Legacy Game",
              "genre": "Action",
              "platform": "GeForce NOW",
              "icon": "gamecontroller.fill",
              "launchOptions": []
            }
            """.utf8
        )

        let game = try JSONDecoder().decode(CloudGame.self, from: legacyJSON)

        XCTAssertEqual(game.id, "legacy-game")
        XCTAssertEqual(game.title, "Legacy Game")
        XCTAssertNil(game.catalogSectionId)
        XCTAssertNil(game.catalogSectionTitle)
        XCTAssertNil(game.contentRatings)
    }

    func testCurrentGFNContentRatingObjectParsesForGameDetails() throws {
        let data = Data(
            #"""
            {
              "contentRatings": {
                "type": "ESRB",
                "categoryKey": "T",
                "contentDescriptorKeys": ["VIOLENCE", "STRONG_LANGUAGE"],
                "interactiveElementKeys": ["USERS_INTERACT", "IN_GAME_PURCHASES"]
              }
            }
            """#.utf8
        )
        let app = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])

        XCTAssertEqual(
            GFNContentRatingParser.labels(from: app["contentRatings"]),
            ["ESRB T", "Violence", "Strong Language", "Users Interact", "In Game Purchases"]
        )
    }

    func testLegacyRatingArraysRemainSupportedAndDeduplicated() throws {
        let data = Data(
            #"""
            {
              "contentRatings": [
                "PEGI 12",
                {"displayName": "USK 12"},
                "PEGI 12"
              ]
            }
            """#.utf8
        )
        let app = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])

        XCTAssertEqual(
            GFNContentRatingParser.labels(from: app["contentRatings"]),
            ["PEGI 12", "USK 12"]
        )
    }

    func testCatalogFallbackPreservesDescriptionsWithoutRestoringStaleLaunchers() throws {
        let cached = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"""
                {
                  "id": "game",
                  "title": "Game",
                  "genre": "Action",
                  "platform": "Steam",
                  "icon": "gamecontroller.fill",
                  "launchAppId": "123",
                  "launchOptions": [{"storefront":"Steam","appId":"123"}],
                  "summary": "Cached description",
                  "stores": ["Steam"],
                  "playType": "ACCOUNT_LINKED",
                  "membershipTierLabel": "ULTIMATE",
                  "contentRatings": ["ESRB T"]
                }
                """#.utf8
            )
        )
        let fetched = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"""
                {
                  "id": "game",
                  "title": "Game",
                  "genre": "Action",
                  "platform": "GeForce NOW",
                  "icon": "gamecontroller.fill",
                  "launchOptions": []
                }
                """#.utf8
            )
        )

        let merged = fetched.fillingMissingMetadata(from: cached)

        XCTAssertEqual(merged.summary, "Cached description")
        XCTAssertEqual(merged.contentRatings, ["ESRB T"])
        XCTAssertNil(merged.launchAppId)
        XCTAssertTrue(merged.launchOptions.isEmpty)
        XCTAssertNil(merged.stores)
        XCTAssertNil(merged.playType)
        XCTAssertNil(merged.membershipTierLabel)
    }

    func testPrintedWasteAutoRoutingMatchesAndroidLatencyWeighting() throws {
        let lowLatency = PrintedWasteZone(
            id: "low-latency",
            region: "US",
            queuePosition: 100,
            etaMs: nil,
            zoneUrl: "https://low-latency.example",
            pingMs: 10,
            isMeasuring: false,
            regionSuffix: "west"
        )
        let shortQueue = PrintedWasteZone(
            id: "short-queue",
            region: "US",
            queuePosition: 1,
            etaMs: nil,
            zoneUrl: "https://short-queue.example",
            pingMs: 50,
            isMeasuring: false,
            regionSuffix: "east"
        )
        let unpinged = PrintedWasteZone(
            id: "unpinged",
            region: "US",
            queuePosition: 0,
            etaMs: nil,
            zoneUrl: "https://unpinged.example",
            pingMs: nil,
            isMeasuring: true,
            regionSuffix: "unknown"
        )

        XCTAssertEqual(
            recommendedPrintedWasteZone(in: [lowLatency, shortQueue, unpinged])?.id,
            lowLatency.id
        )
    }

    func testBombayZoneCanBeSelectedByIDURLAndAutomaticRouting() {
        XCTAssertFalse(StreamZonePolicy.isBlocked("np-bom-01"))
        XCTAssertFalse(StreamZonePolicy.isBlocked("https://np-bom-01.cloudmatchbeta.nvidiagrid.net/"))
        XCTAssertFalse(StreamZonePolicy.isBlocked("NP-BOM-01.CLOUDMATCHBETA.NVIDIAGRID.NET"))
        XCTAssertFalse(StreamZonePolicy.isBlocked("np-bom-02"))

        let blocked = PrintedWasteZone(
            id: "NP-BOM-01",
            region: "IN",
            queuePosition: 1,
            etaMs: nil,
            zoneUrl: "https://np-bom-01.cloudmatchbeta.nvidiagrid.net/",
            pingMs: 1,
            isMeasuring: false,
            regionSuffix: "bom-01"
        )
        let allowed = PrintedWasteZone(
            id: "NP-AMS-02",
            region: "EU",
            queuePosition: 30,
            etaMs: nil,
            zoneUrl: "https://np-ams-02.cloudmatchbeta.nvidiagrid.net/",
            pingMs: 40,
            isMeasuring: false,
            regionSuffix: "ams-02"
        )

        XCTAssertEqual(recommendedPrintedWasteZone(in: [blocked, allowed])?.id, blocked.id)
    }

    func testAndroidBitrateAndLanguageChoicesRemainAvailable() {
        XCTAssertEqual(
            StreamSettingsResolver.bitrateOptionsMbps,
            [0, 5, 10, 15, 20, 25, 30, 35, 40, 50, 60, 75, 100]
        )
        XCTAssertTrue(StreamSettingsResolver.keyboardLayoutOptions.contains { $0.value == "zh-TW" })
        XCTAssertTrue(StreamSettingsResolver.keyboardLayoutOptions.contains { $0.value == "ru-RU" })
        for language in ["th_TH", "vi_VN", "id_ID", "uk_UA", "nl_NL", "no_NO"] {
            XCTAssertTrue(
                StreamSettingsResolver.gameLanguageOptions.contains { $0.value == language },
                "Missing game language \(language)"
            )
        }
    }

    func testSessionLimitsUseAndroidDurationsAcrossMembershipAliases() {
        for alias in ["FREE", "free-tier", nil] as [String?] {
            XCTAssertEqual(
                streamSessionLimit(for: alias),
                StreamSessionLimit(tierLabel: "Free", limitHours: 1, mode: .countdown)
            )
        }

        for alias in ["PRIORITY", "PERFORMANCE", "PREMIUM", "FOUNDERS"] {
            XCTAssertEqual(
                streamSessionLimit(for: alias),
                StreamSessionLimit(tierLabel: "Performance", limitHours: 6, mode: .stopwatch),
                "Incorrect session limit for \(alias)"
            )
        }

        for alias in ["ULTIMATE", "RTX 3080"] {
            XCTAssertEqual(
                streamSessionLimit(for: alias),
                StreamSessionLimit(tierLabel: "Ultimate", limitHours: 8, mode: .stopwatch),
                "Incorrect session limit for \(alias)"
            )
        }
    }

    func testSessionWarningTrackerArmsWithoutWarningOnFirstSample() {
        var tracker = StreamSessionWarningTracker()

        XCTAssertNil(tracker.nextWarning(remainingSeconds: 30 * 60))
        XCTAssertEqual(tracker.previousRemainingSeconds, 30 * 60)
        XCTAssertTrue(tracker.warnedThresholds.isEmpty)
    }

    func testSessionWarningTrackerChoosesMostUrgentSkippedThreshold() {
        var tracker = StreamSessionWarningTracker()

        XCTAssertNil(tracker.nextWarning(remainingSeconds: 10 * 60 + 1))
        XCTAssertEqual(tracker.nextWarning(remainingSeconds: 5 * 60 - 1), 5 * 60)
        XCTAssertEqual(tracker.warnedThresholds, [5 * 60])
    }

    func testSessionWarningTrackerWarnsEachThresholdOnlyOnce() {
        var tracker = StreamSessionWarningTracker()

        XCTAssertNil(tracker.nextWarning(remainingSeconds: 10 * 60 + 1))
        XCTAssertEqual(tracker.nextWarning(remainingSeconds: 10 * 60), 10 * 60)
        XCTAssertNil(tracker.nextWarning(remainingSeconds: 10 * 60 + 1))
        XCTAssertNil(tracker.nextWarning(remainingSeconds: 10 * 60))
        XCTAssertEqual(tracker.warnedThresholds, [10 * 60])
    }

    func testUnicodeInputPacketsCarryOneScalarEachAndKeepTheCharacterLimit() throws {
        let encoder = NativeStreamInputEncoder()
        let text = String(repeating: "a", count: 1_015) + "😀B"
        let batch = encoder.encodeUnicodeText(text)

        XCTAssertEqual(batch.characterCount, text.count)
        XCTAssertEqual(batch.packets.count, text.unicodeScalars.count)
        var reconstructed = ""
        for packet in batch.packets {
            let bytes = [UInt8](packet)
            XCTAssertEqual(Array(bytes.prefix(5)), [0x22, 0x17, 0, 0, 0])
            let scalar = try XCTUnwrap(String(data: packet.dropFirst(5), encoding: .utf8))
            XCTAssertEqual(scalar.unicodeScalars.count, 1)
            reconstructed += scalar
        }
        XCTAssertEqual(reconstructed, text)

        let limited = encoder.encodeUnicodeText(String(repeating: "x", count: 4_100))
        XCTAssertEqual(limited.characterCount, 4_096)
        XCTAssertEqual(limited.packets.count, 4_096)
    }

    // MARK: - Native touch

    func testTouchBatchMatchesTheAndroidWireLayout() throws {
        let encoder = NativeStreamInputEncoder()
        // Protocol 3 is what the handshake settles on, so packets arrive frame-wrapped.
        encoder.setProtocolVersion(3)

        let packet = try XCTUnwrap(
            encoder.encodeTouchBatch([
                NativeTouchRecord(slot: 0, phase: NativeTouchPhase.down, x: 0x1234, y: 0x5678, radiusX: 7, radiusY: 9, timestampUs: 0x0102_0304_0506_0708),
                NativeTouchRecord(slot: 3, phase: NativeTouchPhase.move, x: 65_535, y: 0, timestampUs: 1)
            ])
        )
        let bytes = [UInt8](packet)

        // 10-byte single-message frame, then the payload.
        XCTAssertEqual(bytes[0], 0x23)
        XCTAssertEqual(bytes[9], 0x22)
        let payload = Array(bytes.dropFirst(10))
        XCTAssertEqual(payload.count, 8 + 16 * 2)

        // Opcode 24 little-endian, then size and count big-endian.
        XCTAssertEqual(Array(payload.prefix(4)), [24, 0, 0, 0])
        XCTAssertEqual(Array(payload[4..<6]), [0, UInt8(8 + 32)])
        XCTAssertEqual(Array(payload[6..<8]), [0, 2])

        XCTAssertEqual(payload[8], 0)
        XCTAssertEqual(payload[9], NativeTouchPhase.down)
        XCTAssertEqual(Array(payload[10..<12]), [0x12, 0x34])
        XCTAssertEqual(Array(payload[12..<14]), [0x56, 0x78])
        XCTAssertEqual(payload[14], 7)
        XCTAssertEqual(payload[15], 9)
        XCTAssertEqual(Array(payload[16..<24]), [1, 2, 3, 4, 5, 6, 7, 8])

        XCTAssertEqual(payload[24], 3)
        XCTAssertEqual(payload[25], NativeTouchPhase.move)
        XCTAssertEqual(Array(payload[26..<28]), [0xFF, 0xFF])

        XCTAssertNil(encoder.encodeTouchBatch([]))
    }

    func testTouchSlotsAreReusedRatherThanClimbingWithPointerIdentity() {
        var allocator = NativeTouchSlotAllocator<Int>()

        XCTAssertEqual(allocator.acquire(41), 0)
        XCTAssertEqual(allocator.acquire(42), 1)
        // Re-acquiring an already tracked finger keeps its slot.
        XCTAssertEqual(allocator.acquire(41), 0)
        XCTAssertEqual(allocator.release(41), 0)
        // The freed slot is the lowest one available, not the next integer up.
        XCTAssertEqual(allocator.acquire(43), 0)
        XCTAssertEqual(allocator.activeCount, 2)

        for identity in 100..<106 {
            XCTAssertNotNil(allocator.acquire(identity))
        }
        // Eight concurrent fingers is the host's limit; a ninth is dropped rather than sent.
        XCTAssertNil(allocator.acquire(200))
        XCTAssertNil(allocator.release(200))
    }

    func testTouchPointsUndoLetterboxingAndPresentationZoom() {
        let viewSize = CGSize(width: 1_000, height: 500)
        let streamSize = CGSize(width: 1_920, height: 1_080)

        // 16:9 in a 2:1 view is pillarboxed: 889 points wide, 55.5 points of bar each side.
        let centre = NativeTouchGeometry.streamPoint(
            touch: CGPoint(x: 500, y: 250),
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: false
        )
        XCTAssertEqual(centre.x, 960, accuracy: 0.5)
        XCTAssertEqual(centre.y, 540, accuracy: 0.5)

        // A finger on the pillarbox bar maps outside the picture when clamping is off, which is
        // how the batch builder knows to drop it.
        let onBar = NativeTouchGeometry.streamPoint(
            touch: CGPoint(x: 10, y: 250),
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: false,
            clamp: false
        )
        XCTAssertLessThan(onBar.x, 0)

        // Fill mode really fills, so the same point is inside the picture.
        let stretched = NativeTouchGeometry.streamPoint(
            touch: CGPoint(x: 10, y: 250),
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: true,
            clamp: false
        )
        XCTAssertEqual(stretched.x, 1_920 * 0.01, accuracy: 0.5)

        // Zoomed 2x with no pan, the centre is unmoved and a point halfway to the edge maps to a
        // point a quarter of the way there in the source.
        let zoomedCentre = NativeTouchGeometry.streamPoint(
            touch: CGPoint(x: 500, y: 250),
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: true,
            zoomScale: 2
        )
        XCTAssertEqual(zoomedCentre.x, 960, accuracy: 0.5)
        let zoomedQuarter = NativeTouchGeometry.streamPoint(
            touch: CGPoint(x: 750, y: 250),
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: true,
            zoomScale: 2
        )
        XCTAssertEqual(zoomedQuarter.x, 1_920 * 0.625, accuracy: 0.5)
    }

    func testTouchBatchDropsFingersOffThePictureButNeverSwallowsALift() {
        let viewSize = CGSize(width: 1_000, height: 500)
        let streamSize = CGSize(width: 1_920, height: 1_080)
        var allocator = NativeTouchSlotAllocator<Int>()

        let onPicture = NativeTouchGeometry.buildBatch(
            allocator: &allocator,
            phase: NativeTouchPhase.down,
            pointers: [NativeTouchPointerSample(pointer: 1, location: CGPoint(x: 500, y: 250))],
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: false
        )
        XCTAssertEqual(onPicture.count, 1)
        XCTAssertEqual(onPicture.first?.slot, 0)
        XCTAssertEqual(onPicture.first?.x ?? 0, nativeTouchCoordinateMax / 2, accuracy: 1)

        // A press on the pillarbox bar belongs to nothing and takes no slot.
        let onBar = NativeTouchGeometry.buildBatch(
            allocator: &allocator,
            phase: NativeTouchPhase.down,
            pointers: [NativeTouchPointerSample(pointer: 2, location: CGPoint(x: 4, y: 250))],
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: false
        )
        XCTAssertTrue(onBar.isEmpty)
        XCTAssertEqual(allocator.activeCount, 1)

        // A lift is reported wherever the finger ended up — swallowing one leaves the host holding
        // that contact down for the rest of the session.
        let lift = NativeTouchGeometry.buildBatch(
            allocator: &allocator,
            phase: NativeTouchPhase.up,
            pointers: [NativeTouchPointerSample(pointer: 1, location: CGPoint(x: -400, y: 250))],
            viewSize: viewSize,
            streamSize: streamSize,
            stretchToFill: false
        )
        XCTAssertEqual(lift.count, 1)
        XCTAssertEqual(lift.first?.phase, NativeTouchPhase.up)
        XCTAssertEqual(lift.first?.slot, 0)
        XCTAssertEqual(allocator.activeCount, 0)
    }

    func testEveryHeldFingerIsCancelledWhenTheSurfaceGoesAway() {
        var allocator = NativeTouchSlotAllocator<Int>()
        XCTAssertEqual(allocator.acquire(1), 0)
        XCTAssertEqual(allocator.acquire(2), 1)

        let cancels = NativeTouchGeometry.cancelAll(allocator: &allocator)
        XCTAssertEqual(cancels.count, 2)
        XCTAssertTrue(cancels.allSatisfy { $0.phase == NativeTouchPhase.cancel })
        XCTAssertEqual(Set(cancels.map(\.slot)), [0, 1])
        XCTAssertEqual(allocator.activeCount, 0)
        XCTAssertTrue(NativeTouchGeometry.cancelAll(allocator: &allocator).isEmpty)
    }

    func testNativeTouchReachesTheReliableChannelAsOnePacketPerEvent() {
        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        bridge.configure(protocolVersion: 3, partiallyReliableGamepadMask: 0)

        XCTAssertTrue(
            bridge.sendNativeTouch([
                NativeTouchRecord(slot: 0, phase: NativeTouchPhase.down, x: 100, y: 200),
                NativeTouchRecord(slot: 1, phase: NativeTouchPhase.down, x: 300, y: 400)
            ])
        )
        // One packet, not one per finger, and never on the lossy channel: a dropped lift is
        // uncorrectable.
        XCTAssertEqual(sink.reliablePackets.count, 1)
        XCTAssertTrue(sink.partiallyReliablePackets.isEmpty)
        XCTAssertFalse(bridge.sendNativeTouch([]))
        XCTAssertEqual(sink.reliablePackets.count, 1)
    }

    func testVirtualControllerMergesIntoPrimaryPhysicalControllerLikeAndroid() {
        let physical = NativeStreamGamepadState(
            controllerId: 2,
            buttons: NativeStreamVirtualGamepadButton.a.rawValue,
            leftTrigger: 40,
            rightTrigger: 100,
            leftStickX: 100,
            leftStickY: 200,
            rightStickX: 300,
            rightStickY: 400,
            connected: true
        )
        let virtual = NativeStreamVirtualGamepadState(
            buttons: NativeStreamVirtualGamepadButton.b.rawValue,
            leftTrigger: 80,
            rightTrigger: 20,
            leftStickX: -1_000,
            leftStickY: 1_000,
            rightStickX: -2_000,
            rightStickY: 2_000,
            leftStickActive: true,
            rightStickActive: false
        )

        let merged = NativeStreamGamepadMixer.merging(physical: physical, virtual: virtual)

        XCTAssertEqual(merged.controllerId, 2)
        XCTAssertEqual(
            merged.buttons,
            NativeStreamVirtualGamepadButton.a.rawValue | NativeStreamVirtualGamepadButton.b.rawValue
        )
        XCTAssertEqual(merged.leftTrigger, 80)
        XCTAssertEqual(merged.rightTrigger, 100)
        XCTAssertEqual(merged.leftStickX, -1_000)
        XCTAssertEqual(merged.leftStickY, 1_000)
        XCTAssertEqual(merged.rightStickX, 300)
        XCTAssertEqual(merged.rightStickY, 400)
        XCTAssertTrue(merged.connected)
    }

    func testFortniteUsesItsPersistedMobileTouchLayoutOnlyWhenEnabled() {
        var settings = AppSettings.default
        XCTAssertEqual(
            streamTouchLayoutProfile(gameTitle: "Fortnite Festival", settings: settings),
            "fortnite-mobile"
        )
        XCTAssertEqual(settings.touchLayout(for: "fortnite-mobile"), .fortniteMobile)

        // The Fortnite-only switch has been replaced by the touch-mode picker ported from
        // Android. Turning touch off entirely must still fall back to the default layout.
        settings.touch.nativeTouchMode = .never
        XCTAssertEqual(
            streamTouchLayoutProfile(gameTitle: "FORTNITE", settings: settings),
            "default"
        )
        XCTAssertEqual(
            streamTouchLayoutProfile(gameTitle: "Aimlabs", settings: AppSettings.default),
            "default"
        )
    }

    func testLegacyFortniteTouchFlagMigratesToTouchMode() throws {
        // Payload from a build that predates the touch-mode picker: it has the Fortnite switch
        // and no `touch` object at all. Someone who turned that switch off must not have touch
        // silently re-enabled by the upgrade.
        let legacyOff = Data(#"{"fortnitePrefersNativeTouch":false}"#.utf8)
        let migratedOff = try JSONDecoder().decode(AppSettings.self, from: legacyOff)
        XCTAssertEqual(migratedOff.touch.nativeTouchMode, .never)
        XCTAssertFalse(migratedOff.fortnitePrefersNativeTouch)

        let legacyOn = Data(#"{"fortnitePrefersNativeTouch":true}"#.utf8)
        let migratedOn = try JSONDecoder().decode(AppSettings.self, from: legacyOn)
        XCTAssertEqual(migratedOn.touch.nativeTouchMode, .automatic)
        XCTAssertTrue(migratedOn.fortnitePrefersNativeTouch)

        // An explicit `touch` object always wins over the legacy flag.
        let explicit = Data(#"{"fortnitePrefersNativeTouch":false,"touch":{"nativeTouchMode":"always"}}"#.utf8)
        let migratedExplicit = try JSONDecoder().decode(AppSettings.self, from: explicit)
        XCTAssertEqual(migratedExplicit.touch.nativeTouchMode, .always)
        XCTAssertTrue(migratedExplicit.fortnitePrefersNativeTouch)
    }

    func testSessionReportsBecomeOptInOnceAndPreserveLaterChoice() throws {
        let migrated = try JSONDecoder().decode(
            AppSettings.self,
            from: Data(#"{"showSessionReportAfterStream":true}"#.utf8)
        )
        XCTAssertFalse(migrated.showSessionReportAfterStream)
        XCTAssertEqual(migrated.sessionReportDefaultVersion, 1)

        let optedIn = try JSONDecoder().decode(
            AppSettings.self,
            from: Data(#"{"showSessionReportAfterStream":true,"sessionReportDefaultVersion":1}"#.utf8)
        )
        XCTAssertTrue(optedIn.showSessionReportAfterStream)
        XCTAssertEqual(optedIn.sessionReportDefaultVersion, 1)
    }

    func testNativeTouchFollowsCatalogCapabilityRatherThanTitle() {
        let touchGame = OpenNOWiOSParityTests.makeGame(
            title: "Genshin Impact",
            controls: ["GAMEPAD", "TOUCHSCREEN"]
        )
        let desktopGame = OpenNOWiOSParityTests.makeGame(
            title: "Cyberpunk 2077",
            controls: ["GAMEPAD", "KEYBOARD_MOUSE"]
        )

        XCTAssertTrue(NativeTouchSupport.catalogClaimsTouchSupport(touchGame))
        XCTAssertFalse(NativeTouchSupport.catalogClaimsTouchSupport(desktopGame))

        XCTAssertTrue(NativeTouchSupport.shouldUseNativeTouch(mode: .automatic, game: touchGame))
        XCTAssertFalse(NativeTouchSupport.shouldUseNativeTouch(mode: .automatic, game: desktopGame))
        XCTAssertTrue(NativeTouchSupport.shouldUseNativeTouch(mode: .always, game: desktopGame))
        XCTAssertFalse(NativeTouchSupport.shouldUseNativeTouch(mode: .never, game: touchGame))

        // A session-level choice to use the on-screen controller beats the catalog hint.
        XCTAssertFalse(
            NativeTouchSupport.shouldUseNativeTouchForStream(
                mode: .automatic,
                game: touchGame,
                preferVirtualController: true
            )
        )
    }

    func testSessionLaunchModeAgreesWithTheStreamTouchDecision() {
        let touchGame = OpenNOWiOSParityTests.makeGame(
            title: "Genshin Impact",
            controls: ["TOUCHSCREEN"]
        )
        let desktopGame = OpenNOWiOSParityTests.makeGame(
            title: "Cyberpunk 2077",
            controls: ["GAMEPAD", "KEYBOARD_MOUSE"]
        )

        // The host provisions its virtual input devices from this once. If it disagrees with what
        // the stream decides, touch is dead for the whole session and nothing says so — which is
        // exactly how native touch shipped broken.
        XCTAssertEqual(
            NativeTouchSupport.appLaunchMode(mode: .automatic, game: touchGame),
            .touchFriendly
        )
        XCTAssertEqual(
            NativeTouchSupport.appLaunchMode(mode: .automatic, game: desktopGame),
            .default
        )
        XCTAssertEqual(
            NativeTouchSupport.appLaunchMode(mode: .always, game: desktopGame),
            .touchFriendly
        )
        XCTAssertEqual(
            NativeTouchSupport.appLaunchMode(mode: .never, game: touchGame),
            .default
        )

        // The value on the wire is the one the official client gates its touch pipeline on.
        XCTAssertEqual(GFNAppLaunchMode.default.rawValue, 1)
        XCTAssertEqual(GFNAppLaunchMode.gamepadFriendly.rawValue, 2)
        XCTAssertEqual(GFNAppLaunchMode.touchFriendly.rawValue, 3)
    }

    func testTouchLaunchModeIgnoresTheRequestedVideoProfile() {
        let touchGame = OpenNOWiOSParityTests.makeGame(
            title: "Genshin Impact",
            controls: ["TOUCHSCREEN"]
        )

        // This input preference helper does not decide the allocation identity. The production
        // StreamDeviceProfile resolver separately protects native 4:4:4's desktop color profile.
        for mode in [NativeTouchMode.automatic, .always] {
            XCTAssertEqual(
                NativeTouchSupport.appLaunchMode(mode: mode, game: touchGame),
                .touchFriendly,
                "mode \(mode)"
            )
        }
    }

    func testNative444DefaultsToDesktopWithoutChangingColorOrTouchPreferences() throws {
        let game = Self.makeGame(title: "Touch Game", controls: ["TOUCHSCREEN"])
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredCodec = "H265"
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.hdrEnabled = true
        for mode in [NativeTouchMode.automatic, .always] {
            settings.touch.nativeTouchMode = mode
            let device = StreamDeviceProfile.resolve(game: game, settings: settings, keyboardMouseConnected: false)
            XCTAssertEqual(device, .desktop)
            XCTAssertEqual(device.nvDeviceOS, "WINDOWS")
            XCTAssertEqual(device.nvDeviceType, "DESKTOP")
            XCTAssertEqual(device.appLaunchMode, .gamepadFriendly)
            XCTAssertEqual(settings.touch.nativeTouchMode, mode)
            let color = StreamSettingsResolver.colorQuality(for: settings)
            let features = CloudMatchStreamingFeatureRequest.build(settings: settings,
                profile: StreamSettingsResolver.profile(for: settings), bitDepth: color.bitDepth, chromaFormat: color.chromaFormat)
            XCTAssertEqual(features["bitDepth"] as? Int, 1)
            XCTAssertEqual(features["chromaFormat"] as? Int, 1)
            XCTAssertEqual(features["trueHdr"] as? Bool, true)
        }
        // An old digitizer marker cannot silently reintroduce the Android color downgrade.
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: false, touchProvisionedOverride: true), .desktop)
    }

    func testExperimental444TouchKeepsWindowsColorIdentityAndRespectsInputChoice() {
        let touchGame = Self.makeGame(title: "Touch Game", controls: ["TOUCHSCREEN"])
        let desktopGame = Self.makeGame(title: "Desktop Game", controls: ["KEYBOARD_MOUSE"])
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.hdrEnabled = true
        settings.experimentalDesktop444TouchEnabled = true
        settings.touch.nativeTouchMode = .always
        let device = StreamDeviceProfile.resolve(game: desktopGame, settings: settings, keyboardMouseConnected: false)
        XCTAssertEqual(device, .desktopTouch)
        XCTAssertEqual(device.nvDeviceOS, "WINDOWS")
        XCTAssertEqual(device.nvDeviceType, "DESKTOP")
        XCTAssertEqual(device.userAgent, StreamDeviceProfile.desktop.userAgent)
        XCTAssertEqual(device.clientPlatformName, "windows")
        XCTAssertEqual(device.clientIdentification, "GFN-PC")
        XCTAssertEqual(device.appLaunchMode.rawValue, 3)
        XCTAssertEqual(device.remoteControllersBitmap, 0)
        XCTAssertEqual(device.availableSupportedControllers, [])
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for: settings), .tenBit444)
        XCTAssertTrue(settings.hdrEnabled)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: desktopGame, settings: settings, keyboardMouseConnected: true), .desktopTouch)
        settings.touch.nativeTouchMode = .never
        XCTAssertEqual(StreamDeviceProfile.resolve(game: touchGame, settings: settings, keyboardMouseConnected: false), .desktop)
        settings.touch.nativeTouchMode = .automatic
        XCTAssertEqual(StreamDeviceProfile.resolve(game: desktopGame, settings: settings, keyboardMouseConnected: false), .desktop)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: touchGame, settings: settings, keyboardMouseConnected: false), .desktopTouch)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: touchGame, settings: settings, keyboardMouseConnected: true), .desktop)
    }

    func testNativeTouchClaimRetainsInputProfileAnd420Behavior() {
        let game = Self.makeGame(title: "Desktop Game", controls: ["KEYBOARD_MOUSE"])
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.experimentalDesktop444TouchEnabled = true
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.touch.nativeTouchMode = .always
        // Claiming keeps the allocation's input envelope even after keyboard/mouse hot-plug.
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: true, touchProvisionedOverride: true), .desktopTouch)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: false, touchProvisionedOverride: false), .desktop)
        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings, keyboardMouseConnected: false), .touch)
        settings.experimentalDesktop444TouchEnabled = false
        let touch = StreamDeviceProfile.resolve(game: game, settings: settings, keyboardMouseConnected: false)
        XCTAssertEqual(touch, .touch)
        XCTAssertEqual(touch.nvDeviceOS, "ANDROID")
        XCTAssertEqual(touch.appLaunchMode, .touchFriendly)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: true, touchProvisionedOverride: true), .touch)
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: false, touchProvisionedOverride: false), .desktop)
    }

    func testDesktop444TouchMigrationAndSignatureRequireFreshAllocation() throws {
        let legacy = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertFalse(legacy.experimentalDesktop444TouchEnabled)
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredColorQuality = StreamColorQuality.tenBit444.rawValue
        settings.touch.nativeTouchMode = .always
        let desktop = StreamSettingsResolver.sessionSignature(for: settings)
        XCTAssertTrue(desktop.contains("provisioning=desktop-444-v3"))
        settings.experimentalDesktop444TouchEnabled = true
        let touch = StreamSettingsResolver.sessionSignature(for: settings)
        XCTAssertNotEqual(desktop, touch)
        let restored = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertTrue(restored.experimentalDesktop444TouchEnabled)
        XCTAssertEqual(restored.touch.nativeTouchMode, settings.touch.nativeTouchMode)
        XCTAssertEqual(restored.preferredColorQuality, settings.preferredColorQuality)
        XCTAssertEqual(StreamSettingsResolver.sessionSignature(for: restored), touch)
        settings.touch.nativeTouchMode = .never
        XCTAssertNotEqual(StreamSettingsResolver.sessionSignature(for: settings), touch)
        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        let old420 = StreamSettingsResolver.sessionSignature(for: settings)
        settings.experimentalDesktop444TouchEnabled = false
        XCTAssertEqual(StreamSettingsResolver.sessionSignature(for: settings), old420)
    }

    func testAlwaysTouchProvisioningAndInitialRouteOverridePhysicalInput() {
        let game = Self.makeGame(title: "Touch Game", controls: ["TOUCHSCREEN"])
        XCTAssertTrue(NativeTouchSupport.shouldProvisionNativeTouch(mode: .always, game: game,
            keyboardMouseConnected: true))
        XCTAssertTrue(NativeTouchSupport.shouldStartWithNativeTouch(mode: .always, game: game,
            keyboardMouseConnected: true, provisioned: true, preferVirtualController: false))
        XCTAssertFalse(NativeTouchSupport.shouldStartWithNativeTouch(mode: .always, game: game,
            keyboardMouseConnected: true, provisioned: false, preferVirtualController: false))
        XCTAssertFalse(NativeTouchSupport.shouldStartWithNativeTouch(mode: .always, game: game,
            keyboardMouseConnected: false, provisioned: true, preferVirtualController: true))
        XCTAssertFalse(NativeTouchSupport.shouldStartWithNativeTouch(mode: .automatic, game: game,
            keyboardMouseConnected: true, provisioned: true, preferVirtualController: false))
        XCTAssertTrue(NativeTouchSupport.shouldStartWithNativeTouch(mode: .automatic, game: game,
            keyboardMouseConnected: false, provisioned: true, preferVirtualController: false))
        XCTAssertFalse(NativeTouchSupport.shouldStartWithNativeTouch(mode: .never, game: game,
            keyboardMouseConnected: false, provisioned: true, preferVirtualController: false))
        var settings = AppSettings.default
        settings.touch.nativeTouchMode = .always
        XCTAssertEqual(StreamDeviceProfile.resolve(game: game, settings: settings,
            keyboardMouseConnected: true), .touch)
    }

    func testNVSTTouchTranslationPreservesContactsAndUsesSessionClock() throws {
        for version in [2, 3, 4] {
            let encoder = NativeStreamInputEncoder()
            encoder.setProtocolVersion(version)
            let source = try XCTUnwrap(encoder.encodeTouchBatch([
                NativeTouchRecord(slot: 0, phase: NativeTouchPhase.down, x: 0x1234, y: 0x5678,
                    radiusX: 7, radiusY: 9, timestampUs: 99),
                NativeTouchRecord(slot: 1, phase: NativeTouchPhase.up, x: 0xFFFF, y: 0, timestampUs: 100)
            ]))
            let stamp: UInt64 = 0x0102_0304_0506_0708
            let translated = try NativeStreamNVSTInput.translate(source, timestamp: stamp, sequence: 9)
            XCTAssertEqual(translated.count, 1)
            guard case .touch(let command, let count) = translated.first else {
                return XCTFail("Expected one reliable native touch command")
            }
            XCTAssertEqual(count, 2)
            XCTAssertEqual(command.code, .remoteInput)
            let body = Data([0, 40, 0, 2,
                0, 1, 0x12, 0x34, 0x56, 0x78, 7, 9, 1, 2, 3, 4, 5, 6, 7, 8,
                1, 2, 0xFF, 0xFF, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8])
            let expected = NvstRemoteInput.framed(NvstRemoteInput.packet(type: .lowLevelTouch, body: body),
                framing: .enveloped, sequence: 9, timestampMicroseconds: stamp)
            XCTAssertEqual(command.payload, expected, "Input protocol \(version)")
            XCTAssertThrowsError(try NativeStreamNVSTInput.translate(Data(source.dropLast()), timestamp: stamp, sequence: 10))
        }
    }

    func testExperimental444TouchPreservesEveryDesktopIdentityField() {
        let touch = StreamDeviceProfile.desktopTouch
        let desktop = StreamDeviceProfile.desktop
        XCTAssertEqual(touch.nvDeviceOS, desktop.nvDeviceOS)
        XCTAssertEqual(touch.nvDeviceType, desktop.nvDeviceType)
        XCTAssertEqual(touch.nvDeviceMake, desktop.nvDeviceMake)
        XCTAssertEqual(touch.nvDeviceModel, desktop.nvDeviceModel)
        XCTAssertEqual(touch.userAgent, desktop.userAgent)
        XCTAssertEqual(touch.clientPlatformName, desktop.clientPlatformName)
        XCTAssertEqual(touch.clientIdentification, desktop.clientIdentification)
        XCTAssertEqual(touch.persistsInGameSettings, desktop.persistsInGameSettings)
        XCTAssertEqual(touch.appLaunchMode, .touchFriendly)
        XCTAssertEqual(desktop.appLaunchMode, .gamepadFriendly)
        XCTAssertEqual(StreamDeviceProfile.touch.nvDeviceType, "TABLET")
        XCTAssertEqual(StreamDeviceProfile.touch.nvDeviceOS, "ANDROID")
    }

    // MARK: - Failure classification

    func testFailuresAreClassifiedIntoSomethingActionable() {
        let offline = OpenNOWFailure.classify(
            NSError(domain: NSURLErrorDomain, code: NSURLErrorNotConnectedToInternet),
            context: .catalog
        )
        XCTAssertEqual(offline.kind, .offline)
        XCTAssertEqual(offline.recovery, .retry)
        XCTAssertFalse(offline.message.contains("Error Domain"), "Raw NSError text must never reach the screen")

        let timeout = OpenNOWFailure.classify(
            NSError(domain: NSURLErrorDomain, code: NSURLErrorTimedOut),
            context: .launch
        )
        XCTAssertEqual(timeout.kind, .timeout)

        // Capacity during a launch offers the server picker; elsewhere that would be meaningless.
        let busyLaunch = OpenNOWFailure.classify(
            NSError(domain: "OpenNOW.Session", code: 503),
            context: .launch
        )
        XCTAssertEqual(busyLaunch.kind, .capacity)
        XCTAssertEqual(busyLaunch.recovery, .changeServer)
        let busyElsewhere = OpenNOWFailure.classify(
            NSError(domain: "OpenNOW.Session", code: 503),
            context: .catalog
        )
        XCTAssertEqual(busyElsewhere.recovery, .retry)

        let expired = OpenNOWFailure.classify(
            NSError(domain: "OpenNOW.Auth", code: 0, userInfo: [NSLocalizedDescriptionKey: "invalid_grant"]),
            context: .account
        )
        XCTAssertEqual(expired.kind, .authExpired)
        XCTAssertEqual(expired.recovery, .signIn)
    }

    func testUnknownFailuresCarryACodeWorthPasting() {
        let failure = OpenNOWFailure.classify(
            NSError(domain: "OpenNOW.Weird", code: 918),
            context: .launch
        )
        XCTAssertEqual(failure.kind, .unknown)
        XCTAssertEqual(failure.recovery, .reportProblem)
        XCTAssertEqual(failure.message, "The game couldn't start.")
        XCTAssertEqual(failure.code, "OpenNOW.Weird 918")
    }

    func testServerJSONNeverReachesTheScreenVerbatim() {
        let htmlish = OpenNOWFailure.classify(
            NSError(
                domain: "OpenNOW.Session",
                code: 500,
                userInfo: [NSLocalizedDescriptionKey: "<html><body>Internal Server Error</body></html>"]
            ),
            context: .launch
        )
        XCTAssertFalse(htmlish.message.contains("<html>"))

        // A real sentence from the server is better than anything invented here, and is used.
        let explained = OpenNOWFailure.classify(
            NSError(
                domain: "OpenNOW.Session",
                code: 400,
                userInfo: [NSLocalizedDescriptionKey: #"{"message":"That game is not available in your region."}"#]
            ),
            context: .launch
        )
        XCTAssertEqual(explained.message, "That game is not available in your region.")
    }

    // MARK: - Queue progress

    func testQueueProgressOnlyMovesForward() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 2_000_000)

        // Too few samples to say anything.
        estimator.record(position: 100, at: start)
        XCTAssertNil(estimator.progress())

        for step in 0...5 {
            estimator.record(position: 100 - step * 10, at: start.addingTimeInterval(Double(step) * 30))
        }
        // 50 of 100 consumed.
        XCTAssertEqual(estimator.progress() ?? 0, 0.5, accuracy: 0.001)

        // Further movement only increases it.
        estimator.record(position: 20, at: start.addingTimeInterval(200))
        XCTAssertEqual(estimator.progress() ?? 0, 0.8, accuracy: 0.001)
    }

    func testQueueProgressStaysSilentWhenNothingHasDrained() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 2_000_000)
        for step in 0...5 {
            estimator.record(position: 40, at: start.addingTimeInterval(Double(step) * 30))
        }
        XCTAssertNil(estimator.progress(), "A bar drawn from no movement is a fake bar")
    }

    // MARK: - In-stream behaviour

    func testModeChangeNoticeOnlyFiresOnARealDifference() {
        let requested = StreamVideoProfile(width: 1_920, height: 1_080, fps: 60, maxBitrateKbps: 35_000)

        // Same geometry: silence.
        XCTAssertNil(
            StreamModeChangeNotice.between(requested: requested, deliveredResolution: "1920x1080", reason: .serverNegotiated)
        )
        // No decoded frame yet.
        XCTAssertNil(
            StreamModeChangeNotice.between(requested: requested, deliveredResolution: nil, reason: .serverNegotiated)
        )
        // CloudMatch's provisional monitor profile is below any real stream and must not surface.
        XCTAssertNil(
            StreamModeChangeNotice.between(requested: requested, deliveredResolution: "16x16", reason: .serverNegotiated)
        )
        XCTAssertNil(
            StreamModeChangeNotice.between(requested: requested, deliveredResolution: "garbage", reason: .serverNegotiated)
        )

        let notice = StreamModeChangeNotice.between(
            requested: requested,
            deliveredResolution: "1600x900",
            reason: .serverNegotiated
        )
        XCTAssertNotNil(notice)
        XCTAssertTrue(notice?.message.contains("1600x900") ?? false)
        XCTAssertTrue(notice?.message.contains("1920x1080") ?? false)
    }

    func testModeChangeNoticeBlamesTheRightParty() {
        let requested = StreamVideoProfile(width: 2_560, height: 1_440, fps: 60, maxBitrateKbps: 45_000)
        let recovered = StreamModeChangeNotice.between(
            requested: requested,
            deliveredResolution: "1920x1080",
            reason: .safeRecovery("H265 stalled.")
        )
        // When OpenNOW dropped the profile itself, the copy must not imply the server did it.
        XCTAssertTrue(recovered?.message.contains("keep the stream up") ?? false)
        XCTAssertFalse(recovered?.message.contains("Server chose") ?? true)

        let negotiated = StreamModeChangeNotice.between(
            requested: requested,
            deliveredResolution: "1920x1080",
            reason: .serverNegotiated
        )
        XCTAssertTrue(negotiated?.message.contains("Server chose") ?? false)
    }

    func testStickDeadZoneRescalesRatherThanClips() {
        // Inside the threshold the stick is silent.
        var result = TouchStickMath.applyDeadZone(x: 0.05, y: 0, deadZone: 0.2)
        XCTAssertEqual(result.0, 0, accuracy: 0.0001)
        XCTAssertEqual(result.1, 0, accuracy: 0.0001)

        // Full deflection still reaches full output — clipping would cost the top of the range.
        result = TouchStickMath.applyDeadZone(x: 1, y: 0, deadZone: 0.2)
        XCTAssertEqual(result.0, 1, accuracy: 0.0001)

        // Halfway past the threshold lands halfway through the remaining travel.
        result = TouchStickMath.applyDeadZone(x: 0.6, y: 0, deadZone: 0.2)
        XCTAssertEqual(result.0, 0.5, accuracy: 0.0001)

        // Zero threshold is a straight pass-through.
        result = TouchStickMath.applyDeadZone(x: 0.03, y: -0.04, deadZone: 0)
        XCTAssertEqual(result.0, 0.03, accuracy: 0.0001)
        XCTAssertEqual(result.1, -0.04, accuracy: 0.0001)
    }

    @MainActor
    func testSplitTouchControlsCanHideAndRestoreWithoutOpeningHUD() async throws {
        var settings = AppSettings.default
        settings.touch.controlMode = .splitTouchpad
        settings.hideStreamButtons = true
        settings.streamTutorialCompleted = true
        settings.streamerPreferences.touchControllerVisible = true
        var saved: [Bool] = []
        let coordinator = makeTouchControlsCoordinator(settings: settings, onPreferencesChange: {
            saved.append($0.touchControllerVisible)
        })
        XCTAssertTrue(coordinator.shouldShowVirtualController)
        XCTAssertTrue(coordinator.shouldShowTouchControlsVisibilityButton)
        for _ in 0..<3 {
            coordinator.setTouchControllerVisible(false)
            XCTAssertFalse(coordinator.shouldShowVirtualController)
            XCTAssertFalse(coordinator.virtualControllerInputEnabled)
            XCTAssertTrue(coordinator.shouldShowTouchControlsVisibilityButton, "Hiding must leave a Show controls button")
            coordinator.setTouchControllerVisible(false)
            XCTAssertTrue(coordinator.shouldShowTouchControlsVisibilityButton, "Repeated hide requests must retain the restore path")
            coordinator.setTouchControllerVisible(true)
            XCTAssertTrue(coordinator.shouldShowVirtualController)
            XCTAssertTrue(coordinator.virtualControllerInputEnabled)
            XCTAssertTrue(coordinator.shouldShowTouchControlsVisibilityButton)
            XCTAssertFalse(coordinator.controlsPanelVisible, "Restoring must not require opening the stream HUD")
        }
        XCTAssertEqual(saved, [false, false, true, false, false, true, false, false, true])
        settings.streamerPreferences.touchControllerVisible = false
        let initiallyHidden = makeTouchControlsCoordinator(settings: settings)
        XCTAssertFalse(initiallyHidden.shouldShowTouchControlsVisibilityButton, "Do not add a button when the controller was disabled before the stream")
    }

    @MainActor
    func testNativeTerminationStopsOnceAndIgnoresLateTransportFailures() {
        var events: [NvstSeatTermination] = []
        var failures = 0
        let coordinator = makeTouchControlsCoordinator(settings: .default,
            onTermination: { events.append($0) }, onTransportFailure: { failures += 1 })
        let event = NvstSeatTermination(result: 0x8003_0014, payload: Data())
        coordinator.handleNativeStreamTermination(event)
        coordinator.handleNativeStreamTermination(event)
        coordinator.handleNativeStreamFailure(reason: "late close")
        XCTAssertEqual(events, [event])
        XCTAssertEqual(failures, 0)
        XCTAssertFalse(coordinator.retryAvailable)
    }

    @MainActor
    func testNativeFailureReconcilesOnceAndCanStillAcceptHostTermination() {
        var events: [NvstSeatTermination] = []
        var failures = 0
        let coordinator = makeTouchControlsCoordinator(settings: .default,
            onTermination: { events.append($0) }, onTransportFailure: { failures += 1 })
        coordinator.handleNativeStreamFailure(reason: "connection lost")
        coordinator.handleNativeStreamFailure(reason: "duplicate close")
        XCTAssertEqual(failures, 1)
        XCTAssertEqual(coordinator.detailText, "connection lost")
        let event = NvstSeatTermination(result: 0x8003_0014, payload: Data())
        coordinator.handleNativeStreamTermination(event)
        coordinator.handleNativeStreamFailure(reason: "late close")
        XCTAssertEqual(events, [event])
        XCTAssertEqual(failures, 1)
    }

    @MainActor
    func testNativeFailureReconnectsOnTheSameSessionWhileRetriesRemain() {
        var failures = 0
        let reconnected = expectation(description: "stream reopened")
        let coordinator = makeTouchControlsCoordinator(settings: .default,
            onTransportFailure: { failures += 1 }, onRetry: { reconnected.fulfill() })
        coordinator.handleNativeStreamFailure(reason: "Native NVST video stopped arriving or decoding.")
        coordinator.handleNativeStreamFailure(reason: "duplicate close")
        XCTAssertEqual(coordinator.statusText, "Reconnecting")
        wait(for: [reconnected], timeout: 2)
        XCTAssertEqual(failures, 0, "A reconnect must not hand the failure to session reconciliation")
    }

    @MainActor
    func testNativeReconnectWaitsForBothTheAppAndTheNetwork() {
        var retries = 0
        let coordinator = makeTouchControlsCoordinator(settings: .default, onRetry: { retries += 1 })
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(0.4)) }
        coordinator.handleScenePhase(.background)
        coordinator.handleNetworkPath(satisfied: false, address: nil)
        coordinator.handleNativeStreamFailure(reason: "connection lost")
        coordinator.handleScenePhase(.active)
        settle()
        XCTAssertEqual(retries, 0, "Back in the app but still offline")
        XCTAssertEqual(coordinator.detailText, "Waiting for the network. Your game keeps running.")
        coordinator.handleScenePhase(.background)
        coordinator.handleNetworkPath(satisfied: true, address: "10.0.0.7")
        settle()
        XCTAssertEqual(retries, 0, "Online again but the app is still away")
        coordinator.handleScenePhase(.active)
        settle()
        XCTAssertEqual(retries, 1)
    }

    @MainActor
    func testNativeReconnectReadsTheRetryBudgetWhenTheConnectionDrops() {
        var budgetLeft = false
        var retries = 0
        var failures = 0
        let coordinator = makeTouchControlsCoordinator(settings: .default,
            onTransportFailure: { failures += 1 }, onRetry: { retries += 1 }, retryBudgetLeft: { budgetLeft })
        budgetLeft = true // the parent's count reset after this coordinator was created
        coordinator.handleNativeStreamFailure(reason: "connection lost")
        RunLoop.main.run(until: Date().addingTimeInterval(0.4))
        XCTAssertEqual(retries, 1)
        XCTAssertEqual(failures, 0)

        let exhausted = makeTouchControlsCoordinator(settings: .default,
            onTransportFailure: { failures += 1 }, onRetry: { retries += 1 }, retryBudgetLeft: { false })
        exhausted.handleNativeStreamFailure(reason: "connection lost")
        RunLoop.main.run(until: Date().addingTimeInterval(0.4))
        XCTAssertEqual(retries, 1)
        XCTAssertEqual(failures, 1)
        XCTAssertEqual(exhausted.statusText, "Native NVST failed")
    }

    func testNetworkWatchFlagsOnlyANewAddress() {
        var watch = NativeStreamNetworkWatch()
        XCTAssertFalse(watch.observe(satisfied: true, address: "192.168.1.20"), "The first path sets the baseline")
        XCTAssertFalse(watch.observe(satisfied: false, address: nil))
        XCTAssertFalse(watch.satisfied)
        XCTAssertFalse(watch.observe(satisfied: true, address: "192.168.1.20"), "The same network coming back can resume")
        XCTAssertTrue(watch.observe(satisfied: true, address: "10.0.0.7"), "Another network ends the stream")
        XCTAssertFalse(watch.observe(satisfied: true, address: nil), "An unknown address is not a change")
        XCTAssertFalse(watch.observe(satisfied: true, address: "10.0.0.7"))
    }

    @MainActor
    func testLocalStopIgnoresLateNativeTermination() {
        var events: [NvstSeatTermination] = []
        let coordinator = makeTouchControlsCoordinator(settings: .default, onTermination: { events.append($0) })
        coordinator.stop()
        coordinator.handleNativeStreamTermination(.init(result: 0x8003_0014, payload: Data()))
        XCTAssertTrue(events.isEmpty)
    }

    @MainActor
    func testHardwareMouseDrivesTheGameExceptWhileTheInGameMenuIsOpen() {
        let coordinator = makeTouchControlsCoordinator(settings: .default)
        // On from the start: nothing has to happen first for a mouse to work.
        XCTAssertTrue(coordinator.inputBridge.hardwareMouseForwarding)
        coordinator.controlsPanelVisible = true
        XCTAssertFalse(coordinator.inputBridge.hardwareMouseForwarding)
        coordinator.controlsPanelVisible = false
        XCTAssertTrue(coordinator.inputBridge.hardwareMouseForwarding)
    }

    func testWheelClicksAndTrackpadScrollsReachTheHostAsWheelDeltasUnlessTheMenuIsOpen() {
        // A wheel click is one notch whatever distance iOS reports for it; up is positive.
        XCTAssertEqual(NativeStreamScrollWheelPolicy.discreteDelta(travel: 3), 120)
        XCTAssertEqual(NativeStreamScrollWheelPolicy.discreteDelta(travel: -40), -120)
        XCTAssertEqual(NativeStreamScrollWheelPolicy.discreteDelta(travel: 0), 0)
        // A trackpad scroll is proportional, and too little travel sends nothing yet.
        XCTAssertEqual(NativeStreamScrollWheelPolicy.continuousDelta(travel: 800, surfaceHeight: 800), 2400)
        XCTAssertEqual(NativeStreamScrollWheelPolicy.continuousDelta(travel: -40, surfaceHeight: 800), -120)
        XCTAssertEqual(NativeStreamScrollWheelPolicy.continuousDelta(travel: 0.2, surfaceHeight: 800), 0)
        XCTAssertEqual(NativeStreamScrollWheelPolicy.continuousDelta(travel: 10, surfaceHeight: 0), 0)

        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        bridge.sendHardwareMouseWheel(delta: -120)
        XCTAssertEqual(sink.reliablePackets.count, 1)
        let wheel = Array(sink.reliablePackets[0].suffix(22))
        XCTAssertEqual(Array(wheel[0..<4]), [10, 0, 0, 0])
        XCTAssertEqual(Array(wheel[6..<8]), [0xff, 0x88])

        bridge.sendHardwareMouseWheel(delta: 0)
        bridge.setHardwareMouseForwarding(false)
        bridge.sendHardwareMouseWheel(delta: -120)
        XCTAssertEqual(sink.reliablePackets.count, 1)
    }

    @MainActor
    func testStreamSurfaceReadsScrollGesturesOnItsHostViewWhileItIsOnScreen() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let window = try XCTUnwrap(scene.windows.first(where: \.isKeyWindow))
        let previous = window.rootViewController
        defer { window.rootViewController = previous }
        let bridge = NativeStreamInputBridge()
        let host = NativeStreamHostingController(rootView: AnyView(NativeStreamTouchCaptureView(
            inputBridge: bridge, inputEnabled: true, nativeTouchEnabled: false,
            geometry: { NativeStreamTouchGeometry() }, onZoomGesture: { _, _ in })))
        window.rootViewController = host
        window.makeKeyAndVisible()
        try await Task.sleep(nanoseconds: 300_000_000)

        // Scroll-only pans, on the host's own view so a control drawn above cannot swallow them.
        func scrollTypes() -> [UIScrollTypeMask] {
            (host.view.gestureRecognizers ?? []).compactMap { $0 as? UIPanGestureRecognizer }
                .filter { $0.maximumNumberOfTouches == 0 }.map(\.allowedScrollTypesMask)
        }
        XCTAssertEqual(scrollTypes().count, 2)
        XCTAssertTrue(scrollTypes().contains(.discrete))
        XCTAssertTrue(scrollTypes().contains(.continuous))

        host.rootView = AnyView(Color.black)
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertTrue(scrollTypes().isEmpty)
    }

    @MainActor
    func testInStreamQualityOffersOnlyCodecsTheSessionColourAllowsAndIgnoresApplyWhileDisconnected() {
        var settings = AppSettings.default
        settings.preferredCodec = "Auto"
        settings.maxBitrateMbps = 50
        let sdr = makeTouchControlsCoordinator(settings: settings)
        XCTAssertTrue(sdr.liveStreamQualityAvailable)
        XCTAssertEqual(sdr.liveCodecPreference, "Auto")
        XCTAssertEqual(sdr.liveCodecChoices.first, "Auto")
        XCTAssertTrue(sdr.liveCodecChoices.contains("H264"))
        XCTAssertEqual(sdr.liveBitrateMbps(for: 50), 50)
        XCTAssertEqual(sdr.liveBitrateMbps(for: 48), 50)
        XCTAssertGreaterThanOrEqual(sdr.liveBitrateMbps(for: 0), 5)

        // No media transport yet: nothing to reconnect, so nothing may change.
        sdr.applyLiveStreamQuality(maxBitrateMbps: 20, codec: "H264")
        XCTAssertEqual(sdr.liveCodecPreference, "Auto")
        XCTAssertTrue(sdr.streamQualitySummary.contains("50 Mbps"))
        XCTAssertEqual(sdr.connectionLabel, "WebRTC")

        // The native receiver can only take a change through a reopen; without one, read-only.
        var nativeSettings = settings
        nativeSettings.experimentalNativeNVSTEnabled = true
        let native = makeTouchControlsCoordinator(settings: nativeSettings)
        XCTAssertEqual(native.connectionLabel, "Native NVST")
        XCTAssertFalse(native.liveStreamQualityAvailable)

        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        let tenBit = makeTouchControlsCoordinator(settings: settings)
        XCTAssertFalse(tenBit.liveCodecChoices.contains("H264"))
        XCTAssertEqual(tenBit.liveCodecChoices.first, "Auto")
        XCTAssertTrue(tenBit.sessionColorLabel.hasSuffix("SDR"))
    }

    @MainActor
    private func makeTouchControlsCoordinator(settings: AppSettings,
        onTermination: @escaping (NvstSeatTermination) -> Void = { _ in },
        onTransportFailure: @escaping () -> Void = {},
        onPreferencesChange: @escaping (StreamerPreferences) -> Void = { _ in },
        onRetry: (() -> Void)? = nil,
        retryBudgetLeft: @escaping () -> Bool = { true }) -> NativeStreamCoordinator {
        NativeStreamCoordinator(
            session: Self.makeActiveSession(game: Self.makeGame(title: "Touch controls", controls: []), status: 3),
            settings: settings, membershipTier: "ULTIMATE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: onPreferencesChange,
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onStreamTermination: onTermination, onTransportFailure: onTransportFailure,
            onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Test")) }, onClose: {}, onRetry: onRetry,
            retryBudgetLeft: retryBudgetLeft)
    }

    func testSplitTouchpadUsesLandingPointAndClampsAtFullTravel() {
        var result = TouchpadStickMath.vector(dx: 30, dy: 0, travel: 60, sensitivity: 1, deadZone: 0)
        XCTAssertEqual(result.0, 0.5, accuracy: 0.0001)
        XCTAssertEqual(result.1, 0, accuracy: 0.0001)

        // Upward finger travel maps to positive stick Y, and travel beyond the radius clamps.
        result = TouchpadStickMath.vector(dx: 0, dy: -120, travel: 60, sensitivity: 1, deadZone: 0)
        XCTAssertEqual(result.0, 0, accuracy: 0.0001)
        XCTAssertEqual(result.1, 1, accuracy: 0.0001)

        // Sensitivity can reach full deflection earlier, but never exceed the wire range.
        result = TouchpadStickMath.vector(dx: 30, dy: 0, travel: 60, sensitivity: 2, deadZone: 0)
        XCTAssertEqual(result.0, 1, accuracy: 0.0001)

        result = TouchpadStickMath.vector(dx: 2, dy: 0, travel: 60, sensitivity: 1, deadZone: 0.1)
        XCTAssertEqual(result.0, 0, accuracy: 0.0001)
    }

    func testRetiredMobileGamePresetMigratesWithoutResettingSavedSettings() throws {
        let saved = Data(#"{"controllerRumbleStrength":8,"metal4Enabled":true,"preferredResolution":"2560x1080","preferredAspectRatio":"21:9","touch":{"controllerPreset":"mobileGame","controlMode":"splitTouchpad","joystickDeadZone":0.17,"touchpadSensitivity":1.3,"leftOffsetX":24}}"#.utf8)
        let settings = try JSONDecoder().decode(AppSettings.self, from: saved)
        XCTAssertEqual(settings.touch.controllerPreset, .standard)
        XCTAssertEqual(settings.touch.controlMode, .splitTouchpad)
        XCTAssertEqual(settings.touch.joystickDeadZone, 0.17, accuracy: 0.0001)
        XCTAssertEqual(settings.touch.touchpadSensitivity, 1.3, accuracy: 0.0001)
        XCTAssertEqual(settings.touch.leftOffsetX, 24)
        XCTAssertEqual(settings.controllerRumbleStrength, 8)
        XCTAssertTrue(settings.metal4Enabled)
        XCTAssertEqual(settings.preferredResolution, "2560x1080")
        let encoded = try JSONEncoder().encode(settings)
        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: Any])
        let touch = try XCTUnwrap(json["touch"] as? [String: Any])
        XCTAssertEqual(touch["controllerPreset"] as? String, "standard")
        XCTAssertEqual(try JSONDecoder().decode(AppSettings.self, from: encoded), settings)
        XCTAssertEqual(TouchControllerPreset.allCases, [.standard, .geForceNOW, .xbox])
    }

    func testGeForceNOWPresetKeepsSeparateControlsAndPersistsCustomPositions() throws {
        var settings = TouchSettings()
        settings.controllerPreset = .geForceNOW
        XCTAssertEqual(try JSONDecoder().decode(TouchSettings.self, from: JSONEncoder().encode(settings)), settings)
        XCTAssertTrue(settings.controllerPreset.usesIndependentControls)
        XCTAssertFalse(settings.controllerPreset.supportsControlModeSelection)
        XCTAssertEqual(TouchControllerPreset.standard.next, .geForceNOW)
        XCTAssertEqual(TouchControllerPreset.geForceNOW.next, .xbox)
        XCTAssertEqual(NativeStreamPresetControl.allCases.count, 19)
        XCTAssertEqual(Set(NativeStreamPresetControl.allCases.map(\.id)).count, 19)
        XCTAssertEqual(NativeStreamPresetControl.back.button, .options)
        XCTAssertEqual(NativeStreamPresetControl.start.button, .menu)
        XCTAssertEqual(NativeStreamPresetControl.lb.button, .leftShoulder)
        XCTAssertEqual(NativeStreamPresetControl.rb.button, .rightShoulder)
        XCTAssertEqual(NativeStreamPresetControl.l3.button, .leftStick)
        XCTAssertEqual(NativeStreamPresetControl.r3.button, .rightStick)
        XCTAssertNil(NativeStreamPresetControl.hub.button) // Opens local controls, without sending a host button.
        var layout = TouchControlLayout.standard
        layout.independentPositions[NativeStreamPresetControl.hub.layoutID(for: .geForceNOW)] = .init(x: 0.6, y: 0.1)
        layout.independentPositions["faceA"] = .init(x: 0.7, y: 0.8)
        XCTAssertEqual(try JSONDecoder().decode(TouchControlLayout.self, from: JSONEncoder().encode(layout)), layout)
    }

    func testSessionBatteryIgnoresUnknownReadingsAndUsesFirstAvailableLevel() {
        var battery = StreamSessionBattery()
        battery.record(percent: nil, charging: false)
        battery.record(percent: -1, charging: false)
        battery.record(percent: 101, charging: false)
        XCTAssertNil(battery.change)
        battery.record(percent: 82, charging: false)
        battery.record(percent: 76, charging: false)
        XCTAssertEqual(battery.startPercent, 82)
        XCTAssertEqual(battery.change, -6)
        XCTAssertEqual(battery.changeText, "6% used")
        battery.record(percent: nil, charging: false)
        XCTAssertEqual(battery.currentPercent, 76)
    }

    func testSessionBatteryLabelsChargingAsNetChange() {
        var battery = StreamSessionBattery()
        battery.record(percent: 70, charging: false)
        battery.record(percent: 65, charging: false)
        battery.record(percent: 74, charging: true)
        XCTAssertEqual(battery.changeText, "+4% net")
        XCTAssertTrue(battery.summary.contains("Charging"))
        battery.record(percent: 69, charging: false)
        XCTAssertEqual(battery.changeText, "-1% net")
        XCTAssertTrue(battery.includedCharging)
        XCTAssertFalse(battery.charging)
    }

    @MainActor
    func testSessionHistoryPersistsCompletedMetadataBatteryAndDeletion() throws {
        let suite = "OpenNOW.tests.history.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let history = StreamSessionHistoryStore(defaults: defaults)
        let start = Date(timeIntervalSince1970: 1000)
        var record = StreamSessionRecord(gameTitle: "Control", resolution: "2560×1080",
            targetFPS: 120, codec: "H.265", hdr: true, transport: "Native NVST", at: start)
        record.battery.record(percent: 90, charging: false)
        history.update(record, force: true)
        record.updatedAt = start.addingTimeInterval(3661)
        record.endedAt = record.updatedAt
        record.battery.record(percent: 80, charging: false)
        history.update(record, force: true)
        let restored = StreamSessionHistoryStore(defaults: defaults)
        XCTAssertEqual(restored.records, [record])
        XCTAssertEqual(restored.records[0].durationText, "1h 1m")
        XCTAssertEqual(restored.records[0].battery.changeText, "10% used")
        restored.delete(at: IndexSet(integer: 0))
        XCTAssertTrue(StreamSessionHistoryStore(defaults: defaults).records.isEmpty)
    }

    @MainActor
    func testSessionHistoryRecoversInterruptedSessionAtLastCheckpointAndBoundsStorage() throws {
        let suite = "OpenNOW.tests.history.\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let history = StreamSessionHistoryStore(defaults: defaults)
        let start = Date(timeIntervalSince1970: 1000)
        var record = StreamSessionRecord(gameTitle: "Game", resolution: "1920×1080",
            targetFPS: 60, codec: "H.265", hdr: false, transport: "WebRTC", at: start)
        record.updatedAt = start.addingTimeInterval(125)
        history.update(record, force: true)
        let recovered = StreamSessionHistoryStore(defaults: defaults)
        XCTAssertEqual(recovered.records.first?.endedAt, record.updatedAt)
        XCTAssertEqual(recovered.records.first?.duration, 125)
        XCTAssertEqual(recovered.records.first?.interrupted, true)
        for index in 0...StreamSessionHistoryStore.maximumRecords {
            var completed = StreamSessionRecord(gameTitle: "Game \(index)", resolution: "1920×1080",
                targetFPS: 60, codec: "H.265", hdr: false, transport: "WebRTC",
                at: start.addingTimeInterval(Double(index + 1)))
            completed.endedAt = completed.updatedAt
            recovered.update(completed, force: true)
        }
        XCTAssertEqual(recovered.records.count, StreamSessionHistoryStore.maximumRecords)
        XCTAssertEqual(recovered.records.first?.gameTitle, "Game 100")
        XCTAssertEqual(StreamSessionHistoryStore(defaults: defaults).records, recovered.records)
    }

    func testSessionBatteryHUDMetricDefaultsOffAndPersistsWhenEnabled() throws {
        var metrics = try JSONDecoder().decode(StreamStatsMetrics.self, from: Data("{}".utf8))
        XCTAssertFalse(metrics.sessionBattery)
        let originalCount = metrics.enabledCount
        metrics.sessionBattery = true
        XCTAssertEqual(metrics.enabledCount, originalCount + 1)
        XCTAssertEqual(try JSONDecoder().decode(StreamStatsMetrics.self, from: JSONEncoder().encode(metrics)), metrics)
    }

    func testOlderSingleMetricHUDSettingsDoNotEnableRenderingReadouts() throws {
        let saved = Data(#"{"fps":true,"ping":false,"battery":false,"connection":false}"#.utf8)
        let metrics = try JSONDecoder().decode(StreamStatsMetrics.self, from: saved)
        XCTAssertTrue(metrics.fps)
        XCTAssertFalse(metrics.displayedFPS)
        XCTAssertFalse(metrics.renderer)
        XCTAssertFalse(metrics.gpu)
        XCTAssertEqual(metrics.enabledCount, 1)
    }

    func testRenderingHUDMetricsPersistAsIndependentSelections() throws {
        let selections: [WritableKeyPath<StreamStatsMetrics, Bool>] = [\.displayedFPS, \.renderer, \.gpu]
        for selected in selections {
            var metrics = StreamStatsMetrics()
            metrics.fps = false
            metrics.ping = false
            metrics.battery = false
            metrics.connection = false
            metrics[keyPath: selected] = true
            XCTAssertTrue(metrics.isMinimallyPopulated)
            XCTAssertEqual(metrics.enabledCount, 1)
            let restored = try JSONDecoder().decode(StreamStatsMetrics.self, from: JSONEncoder().encode(metrics))
            XCTAssertEqual(restored, metrics)
        }
    }

    func testOlderTouchSettingsDefaultToVirtualSticks() throws {
        let data = Data("{}".utf8)
        let settings = try JSONDecoder().decode(TouchSettings.self, from: data)
        XCTAssertEqual(settings.controlMode, .virtualSticks)
        XCTAssertEqual(settings.controllerPreset, .standard)
        XCTAssertEqual(settings.touchpadSensitivity, 1, accuracy: 0.0001)
    }

    func testControllerCursorCurveKeepsPrecisionNearCentre() {
        // A resting stick must produce nothing, or the cursor walks across the screen.
        XCTAssertEqual(NativeStreamInputBridge.curvedStickAxis(0.1, deadZone: 0.12), 0, accuracy: 0.0001)
        // Full deflection is full speed.
        XCTAssertEqual(NativeStreamInputBridge.curvedStickAxis(1, deadZone: 0.12), 1, accuracy: 0.0001)
        // Squared response: half the travel is a quarter of the speed, which is what makes fine
        // aiming possible with a thumbstick.
        let half = NativeStreamInputBridge.curvedStickAxis(0.56, deadZone: 0.12)
        XCTAssertEqual(half, 0.25, accuracy: 0.01)
        // Sign is preserved.
        XCTAssertLessThan(NativeStreamInputBridge.curvedStickAxis(-1, deadZone: 0.12), 0)
    }

    func testPhysicalMouseYUsesHostScreenCoordinates() {
        let upward = NativeStreamMouseCoordinatePolicy.hostDelta(deltaX: 4, deltaY: 9)
        XCTAssertEqual(upward.x, 4)
        XCTAssertEqual(upward.y, -9)

        let downward = NativeStreamMouseCoordinatePolicy.hostDelta(deltaX: -3, deltaY: -7)
        XCTAssertEqual(downward.x, -3)
        XCTAssertEqual(downward.y, 7)
    }

    func testDecoderRecoveryRequiresSustainedLocalOverloadEvidence() {
        var gate = NativeStreamDecoderRecoveryGate(badSamplesBeforeRecovery: 3)
        for _ in 0..<2 {
            XCTAssertFalse(gate.observe(
                receivedFPS: 60,
                decodedFPS: 34,
                decodeMs: 38,
                requestedFPS: 60,
                advancedCodecActive: true,
                recoveryEligible: true
            ))
        }
        XCTAssertTrue(gate.observe(
            receivedFPS: 60,
            decodedFPS: 34,
            decodeMs: 38,
            requestedFPS: 60,
            advancedCodecActive: true,
            recoveryEligible: true
        ))
        XCTAssertFalse(gate.observe(
            receivedFPS: 60,
            decodedFPS: 34,
            decodeMs: 38,
            requestedFPS: 60,
            advancedCodecActive: true,
            recoveryEligible: true
        ))
    }

    func testDecoderRecoveryDoesNotBlameNetworkOrH264() {
        var gate = NativeStreamDecoderRecoveryGate(badSamplesBeforeRecovery: 2)
        for _ in 0..<4 {
            XCTAssertFalse(gate.observe(
                receivedFPS: 18,
                decodedFPS: 18,
                decodeMs: 40,
                requestedFPS: 60,
                advancedCodecActive: true,
                recoveryEligible: true
            ))
            XCTAssertFalse(gate.observe(
                receivedFPS: 60,
                decodedFPS: 30,
                decodeMs: 40,
                requestedFPS: 60,
                advancedCodecActive: false,
                recoveryEligible: true
            ))
        }
    }

    func testPacketLossRecoveryRequestsOneKeyframeAfterCongestionClears() {
        var gate = NativeStreamPacketLossRecoveryGate(
            badSamplesBeforeArmed: 2,
            minimumPacketSample: 100,
            cooldownSamples: 2
        )
        XCTAssertFalse(gate.observe(lostDelta: 10, receivedDelta: 90, recoveryEligible: true))
        XCTAssertFalse(gate.observe(lostDelta: 8, receivedDelta: 92, recoveryEligible: true))
        XCTAssertTrue(gate.observe(lostDelta: 0, receivedDelta: 120, recoveryEligible: true))
        XCTAssertFalse(gate.observe(lostDelta: 0, receivedDelta: 120, recoveryEligible: true))

        // Counter resets and inactive transports cannot arm or fire recovery.
        XCTAssertFalse(gate.observe(lostDelta: nil, receivedDelta: nil, recoveryEligible: true))
        XCTAssertFalse(gate.observe(lostDelta: 10, receivedDelta: 90, recoveryEligible: false))
    }

    func testSignalingFailureDispositionAndStableMediaPreservation() {
        XCTAssertEqual(
            nativeStreamSignalingFailureDisposition("Expected HTTP 101 but received 404 Not Found http=404"),
            .recoverSession
        )
        XCTAssertEqual(nativeStreamSignalingFailureDisposition("http=410 Gone"), .sessionEnded)
        XCTAssertEqual(nativeStreamSignalingFailureDisposition("http=503 Service Unavailable"), .retrySignaling)
        XCTAssertEqual(nativeStreamSignalingFailureDisposition("code=1000"), .retryTransport)

        XCTAssertTrue(nativeStreamShouldPreserveMediaAfterSignalingFailure(.retryTransport, mediaConnected: true))
        XCTAssertTrue(nativeStreamShouldPreserveMediaAfterSignalingFailure(.retrySignaling, mediaConnected: true))
        XCTAssertFalse(nativeStreamShouldPreserveMediaAfterSignalingFailure(.recoverSession, mediaConnected: true))
        XCTAssertFalse(nativeStreamShouldPreserveMediaAfterSignalingFailure(.sessionEnded, mediaConnected: true))
        XCTAssertFalse(nativeStreamShouldPreserveMediaAfterSignalingFailure(.retryTransport, mediaConnected: false))
    }

    func testQueueReadyChimeAnnouncesOncePerSession() {
        QueueReadyAlert.reset()
        QueueReadyAlert.announceIfNeeded(sessionId: "a", isReady: true, enabled: true)
        XCTAssertTrue(QueueReadyAlert.hasAnnounced(sessionId: "a"))

        // Repeated ready polls must not chime again.
        QueueReadyAlert.announceIfNeeded(sessionId: "a", isReady: true, enabled: true)
        XCTAssertTrue(QueueReadyAlert.hasAnnounced(sessionId: "a"))

        // Not ready, or disabled, records nothing.
        QueueReadyAlert.announceIfNeeded(sessionId: "b", isReady: false, enabled: true)
        XCTAssertFalse(QueueReadyAlert.hasAnnounced(sessionId: "b"))
        QueueReadyAlert.announceIfNeeded(sessionId: "c", isReady: true, enabled: false)
        XCTAssertFalse(QueueReadyAlert.hasAnnounced(sessionId: "c"))

        // A relaunch of the same session id can chime again once it has been forgotten.
        QueueReadyAlert.forget(sessionId: "a")
        QueueReadyAlert.announceIfNeeded(sessionId: "a", isReady: true, enabled: true)
        XCTAssertTrue(QueueReadyAlert.hasAnnounced(sessionId: "a"))
        QueueReadyAlert.reset()
    }

    // MARK: - Bug reports

    func testBugReportDescriptionNeedsSubstanceNotJustLength() {
        // Long enough by character count, but says nothing.
        let padded = String(repeating: "aaaa ", count: 20)
        XCTAssertNotNil(BugReportValidation.descriptionError(padded))

        // The same word repeated clears the word count but not the distinct-word floor.
        let repeated = Array(repeating: "broken", count: 12).joined(separator: " ")
        XCTAssertNotNil(BugReportValidation.descriptionError(repeated))

        // Too short.
        XCTAssertNotNil(BugReportValidation.descriptionError("it doesnt work"))

        // Punctuation does not count toward the meaningful-character floor.
        XCTAssertNotNil(BugReportValidation.descriptionError(String(repeating: ".", count: 200)))

        // A real report passes.
        let real = """
        I launched Cyberpunk on the US Southwest server and the picture froze after about \
        thirty seconds while the audio kept playing. Reconnecting did not help; ending the \
        session and starting again did.
        """
        XCTAssertNil(BugReportValidation.descriptionError(real))
    }

    func testBugReportTitleRejectsMashingAndEmptiness() {
        XCTAssertNotNil(BugReportValidation.titleError(""))
        XCTAssertNotNil(BugReportValidation.titleError("   "))
        XCTAssertNotNil(BugReportValidation.titleError("bug"))
        XCTAssertNotNil(BugReportValidation.titleError("aaaaaaaaaaaa"))
        XCTAssertNil(BugReportValidation.titleError("Video freezes but audio continues"))
    }

    func testBugReportProgressCopyCountsOnlyMeaningfulCharacters() {
        XCTAssertEqual(BugReportValidation.meaningfulCharacterCount("ab! cd?"), 4)
        XCTAssertEqual(BugReportValidation.meaningfulCharacterCount("12 34"), 4)
        let progress = BugReportValidation.descriptionProgress("short")
        XCTAssertTrue(progress?.contains("5 / 50") ?? false, "Progress should show real characters, got \(progress ?? "nil")")
    }

    func testReporterIdIsStableNamespacedAndNotTheRawDeviceId() {
        let deviceId = "8F1C0F7E-0000-4000-8000-ABCDEF012345"
        guard let first = BugReportReporter.reporterId(stableDeviceId: deviceId) else {
            return XCTFail("Expected a reporter id")
        }
        XCTAssertEqual(first, BugReportReporter.reporterId(stableDeviceId: deviceId), "Must be stable")
        XCTAssertTrue(BugReportReporter.isValid(first))
        XCTAssertTrue(first.hasPrefix("br1_"))
        XCTAssertEqual(first.count, 4 + 64)
        XCTAssertFalse(first.contains(deviceId), "The raw device ID must never be uploaded")

        // A different install is a different reporter.
        XCTAssertNotEqual(first, BugReportReporter.reporterId(stableDeviceId: "other-device"))
        XCTAssertNil(BugReportReporter.reporterId(stableDeviceId: "   "))
        XCTAssertFalse(BugReportReporter.isValid("br1_short"))
        XCTAssertFalse(BugReportReporter.isValid(String(repeating: "a", count: 64)))
    }

    func testBugReportServerErrorPrefersTheServersOwnMessage() {
        let banned = """
        {"ok":false,"error":{"code":"REPORTER_BANNED","message":"Bug reporting is disabled for this installation.","retryable":false}}
        """
        guard case .server(let code, let message, let retryable) =
                BugReportClient.parseServerError(body: banned, status: 403) else {
            return XCTFail("Expected a server error")
        }
        XCTAssertEqual(code, "REPORTER_BANNED")
        XCTAssertEqual(message, "Bug reporting is disabled for this installation.")
        XCTAssertFalse(retryable)

        // An HTML proxy page must not reach the screen.
        guard case .server(_, let fallback, _) =
                BugReportClient.parseServerError(body: "<html><body>502 Bad Gateway</body></html>", status: 502) else {
            return XCTFail("Expected a server error")
        }
        XCTAssertFalse(fallback.contains("<html>"))
        XCTAssertTrue(fallback.contains("502"))

        // Rate limits are retryable even when the server does not say so.
        guard case .server(_, _, let rateLimited) =
                BugReportClient.parseServerError(body: "{}", status: 429) else {
            return XCTFail("Expected a server error")
        }
        XCTAssertTrue(rateLimited)
    }

    func testBugReportRequestIsRejectedBeforeItLeavesTheDevice() {
        let valid = BugReportSubmission(
            title: "Video freezes but audio continues",
            description: """
            I launched Cyberpunk on the US Southwest server and the picture froze after about \
            thirty seconds while the audio kept playing. Reconnecting did not help.
            """,
            versionName: "1.1",
            versionCode: "100",
            reporterId: BugReportReporter.reporterId(stableDeviceId: "device")!,
            metadata: "{}",
            attachments: []
        )
        XCTAssertNoThrow(try BugReportClient.buildRequest(valid))

        var badReporter = valid
        badReporter = BugReportSubmission(
            title: valid.title,
            description: valid.description,
            versionName: valid.versionName,
            versionCode: valid.versionCode,
            reporterId: "not-a-reporter-id",
            metadata: valid.metadata,
            attachments: valid.attachments
        )
        XCTAssertThrowsError(try BugReportClient.buildRequest(badReporter))

        let tooManyFiles = BugReportSubmission(
            title: valid.title,
            description: valid.description,
            versionName: valid.versionName,
            versionCode: valid.versionCode,
            reporterId: valid.reporterId,
            metadata: valid.metadata,
            attachments: (0..<6).map {
                BugReportAttachment(fileName: "log\($0).txt", contentType: "text/plain", data: Data())
            }
        )
        XCTAssertThrowsError(try BugReportClient.buildRequest(tooManyFiles))

        let oversizedFile = BugReportSubmission(
            title: valid.title,
            description: valid.description,
            versionName: valid.versionName,
            versionCode: valid.versionCode,
            reporterId: valid.reporterId,
            metadata: valid.metadata,
            attachments: [
                BugReportAttachment(
                    fileName: "large.log",
                    contentType: "text/plain",
                    data: Data(count: BugReportEndpoint.maxFileBytes + 1)
                )
            ]
        )
        XCTAssertThrowsError(try BugReportClient.buildRequest(oversizedFile))
    }

    func testBugReportRequestCarriesTheRedactedDebugFile() throws {
        let submission = BugReportSubmission(
            title: "First session has no game audio",
            description: "I launched a game for the first time and video started normally, but no sound played from the phone speakers.",
            versionName: "1.1",
            versionCode: "103",
            reporterId: BugReportReporter.reporterId(stableDeviceId: "device")!,
            metadata: "{}",
            attachments: [
                BugReportAttachment(
                    fileName: "opennow-ios-logs-20260827-120000.txt",
                    contentType: "text/plain; charset=utf-8",
                    data: Data("strictRedaction=true\nlastError=none\n".utf8)
                ),
                BugReportAttachment(
                    fileName: "stream-state.json",
                    contentType: "application/json",
                    data: Data("{}".utf8)
                )
            ]
        )

        let request = try BugReportClient.buildRequest(submission)
        XCTAssertEqual(request.url, BugReportEndpoint.url)
        XCTAssertEqual(request.url?.absoluteString, "https://api.printedwaste.com/releases/opennow-ios/bug-reports")
        let body = String(decoding: try XCTUnwrap(request.httpBody), as: UTF8.self)
        XCTAssertTrue(body.contains("name=\"platform\"\r\n\r\nios"))
        XCTAssertEqual(body.components(separatedBy: "name=\"files\"").count - 1, 2)
        XCTAssertTrue(body.contains("filename=\"opennow-ios-logs-20260827-120000.txt\""))
        XCTAssertTrue(body.contains("filename=\"stream-state.json\""))
        XCTAssertTrue(body.contains("strictRedaction=true"))
    }

    func testBugReportReceiptIsRequiredAndBounded() {
        XCTAssertNil(BugReportClient.reference(from: #"{"ok":true}"#))
        XCTAssertEqual(
            BugReportClient.reference(from: #"{"ok":true,"reportId":"  BR-123  "}"#),
            "BR-123"
        )
        let longID = String(repeating: "x", count: 200)
        XCTAssertEqual(
            BugReportClient.reference(from: #"{"id":"\#(longID)"}"#)?.count,
            160
        )
    }

    func testBugReportMetadataCarriesTheKnownIssueDecision() throws {
        let deck = BugReportPreflightDeck(items: [
            BugReportPreflightItem(label: "Device", value: "iPhone16,1, iOS 18.2"),
            BugReportPreflightItem(
                label: "Known issue",
                value: "Resolution drops on a weak connection",
                kind: .knownIssue(key: "ios-resolution-fallback-weak-link")
            )
        ])
        let json = BugReportMetadata.build(deck: deck, overridesKnownIssue: true)
        let parsed = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any]
        )
        XCTAssertEqual(parsed["platform"] as? String, "ios")
        XCTAssertEqual(parsed["knownIssueKey"] as? String, "ios-resolution-fallback-weak-link")
        XCTAssertEqual(parsed["knownIssueOverride"] as? Bool, true)
        let preflight = try XCTUnwrap(parsed["preflight"] as? [String: String])
        XCTAssertEqual(preflight["Device"], "iPhone16,1, iOS 18.2")

        // No known issue means no override key at all, rather than a false one.
        let plain = BugReportMetadata.build(
            deck: BugReportPreflightDeck(items: [deck.items[0]]),
            overridesKnownIssue: false
        )
        let plainParsed = try XCTUnwrap(
            try JSONSerialization.jsonObject(with: Data(plain.utf8)) as? [String: Any]
        )
        XCTAssertNil(plainParsed["knownIssueOverride"])
    }

    // MARK: - Launch conflict

    func testLaunchOverALiveSessionAsksBeforeDiscardingIt() {
        let running = Self.makeGame(title: "Halo Infinite", controls: ["GAMEPAD"])
        let wanted = Self.makeGame(title: "Cyberpunk 2077", controls: ["GAMEPAD"])
        let request = PendingLaunchRequest(game: wanted, zoneUrl: nil, launchOption: nil)

        // Queued, setting up and ready all hold a rig, so all three must confirm.
        for status in 1...3 {
            let conflict = LaunchConflict.between(
                active: Self.makeActiveSession(game: running, status: status),
                request: request
            )
            XCTAssertNotNil(conflict, "status \(status) holds a rig and must warn before being discarded")
            XCTAssertTrue(conflict?.message.contains("Halo Infinite") ?? false)
            XCTAssertTrue(conflict?.message.contains("Cyberpunk 2077") ?? false)
        }
    }

    func testLaunchConflictStaysQuietWhenThereIsNothingToLose() {
        let running = Self.makeGame(title: "Halo Infinite", controls: ["GAMEPAD"])
        let wanted = Self.makeGame(title: "Cyberpunk 2077", controls: ["GAMEPAD"])

        // No session at all.
        XCTAssertNil(
            LaunchConflict.between(
                active: nil,
                request: PendingLaunchRequest(game: wanted, zoneUrl: nil, launchOption: nil)
            )
        )

        // Relaunching the same game claims the existing session rather than replacing it.
        XCTAssertNil(
            LaunchConflict.between(
                active: Self.makeActiveSession(game: running, status: 2),
                request: PendingLaunchRequest(game: running, zoneUrl: nil, launchOption: nil)
            )
        )

        // A session that has already released its rig is not worth a dialog.
        for status in [0, 4, 5, 6, 7] {
            XCTAssertNil(
                LaunchConflict.between(
                    active: Self.makeActiveSession(game: running, status: status),
                    request: PendingLaunchRequest(game: wanted, zoneUrl: nil, launchOption: nil)
                ),
                "status \(status) no longer holds a rig"
            )
        }
    }

    private static func makeActiveSession(game: CloudGame, status: Int) -> ActiveSession {
        ActiveSession(
            id: "session-\(game.id)",
            game: game,
            startedAt: Date(timeIntervalSince1970: 1_000_000),
            status: status,
            queuePosition: nil,
            seatSetupStep: nil,
            serverIp: nil,
            mediaIp: nil,
            mediaPort: 0,
            signalingServer: nil,
            signalingUrl: nil,
            iceServers: [],
            zone: "test",
            streamingBaseUrl: "https://example.invalid",
            clientId: "client",
            deviceId: "device",
            adState: nil
        )
    }

    // MARK: - Queue trend

    func testQueueEstimateStaysSilentUntilItHasEvidence() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 1_000_000)

        // One reading says nothing.
        estimator.record(position: 50, at: start)
        XCTAssertEqual(estimator.trend(now: start), .unknown)
        XCTAssertNil(estimator.estimate(now: start))
        XCTAssertNil(estimator.supportLine(now: start))

        // Two more readings twenty seconds apart is still under the observation floor.
        estimator.record(position: 48, at: start.addingTimeInterval(10))
        estimator.record(position: 46, at: start.addingTimeInterval(20))
        XCTAssertEqual(estimator.trend(now: start.addingTimeInterval(20)), .unknown)
        XCTAssertNil(estimator.estimate(now: start.addingTimeInterval(20)))
    }

    func testQueueEstimateIsARangeDerivedFromObservedMovement() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 1_000_000)
        // Twelve positions consumed over two minutes = six per minute, eighteen left.
        for step in 0...4 {
            estimator.record(position: 30 - step * 3, at: start.addingTimeInterval(Double(step) * 30))
        }
        let now = start.addingTimeInterval(120)

        guard case .moving(let perMinute) = estimator.trend(now: now) else {
            return XCTFail("Expected a moving trend")
        }
        XCTAssertEqual(perMinute, 6, accuracy: 0.01)

        let estimate = estimator.estimate(now: now)
        XCTAssertNotNil(estimate)
        // 18 remaining at 6/min is 3 minutes; the band is deliberately wide around it.
        XCTAssertLessThanOrEqual(estimate?.lowMinutes ?? 0, 3)
        XCTAssertGreaterThanOrEqual(estimate?.highMinutes ?? 0, 3)
        XCTAssertGreaterThan(estimate?.highMinutes ?? 0, estimate?.lowMinutes ?? 0)
        XCTAssertTrue(estimator.supportLine(now: now)?.contains("Moving") ?? false)
    }

    func testQueueEstimateWithdrawsWhenTheQueueStalls() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 1_000_000)
        for step in 0...4 {
            estimator.record(position: 30 - step * 3, at: start.addingTimeInterval(Double(step) * 30))
        }
        // Nothing changes for two more minutes.
        let stalled = start.addingTimeInterval(240)
        estimator.record(position: 18, at: stalled)

        XCTAssertEqual(estimator.trend(now: stalled), .holding)
        XCTAssertNil(estimator.estimate(now: stalled), "A stalled queue must not keep publishing an ETA")
        XCTAssertEqual(estimator.supportLine(now: stalled), "Queue is holding")
    }

    func testQueueSlippingBackwardsIsNamedRatherThanHidden() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 1_000_000)
        estimator.record(position: 20, at: start)
        estimator.record(position: 18, at: start.addingTimeInterval(30))
        estimator.record(position: 26, at: start.addingTimeInterval(60))

        XCTAssertEqual(estimator.trend(now: start.addingTimeInterval(60)), .slipped)
        XCTAssertNil(estimator.estimate(now: start.addingTimeInterval(60)))
        XCTAssertTrue(estimator.supportLine(now: start.addingTimeInterval(60))?.contains("moved back") ?? false)
    }

    func testQueueEstimatorDropsSamplesOlderThanItsWindow() {
        var estimator = QueueTrendEstimator()
        let start = Date(timeIntervalSince1970: 1_000_000)
        estimator.record(position: 500, at: start)
        // Twenty minutes later the first reading describes a queue that no longer exists.
        for step in 0...4 {
            estimator.record(position: 20 - step * 2, at: start.addingTimeInterval(1_200 + Double(step) * 30))
        }
        XCTAssertFalse(
            estimator.samples.contains { $0.position == 500 },
            "Samples outside the window must be pruned or the rate is nonsense"
        )
    }

    func testQueuePhaseCopyNamesEachStage() {
        XCTAssertEqual(
            QueuePhaseCopy.heroSupport(position: nil, seatSetupStep: nil, status: 1, isLaunching: true),
            "Asking for a rig"
        )
        XCTAssertEqual(
            QueuePhaseCopy.heroSupport(position: 1, seatSetupStep: nil, status: 1, isLaunching: false),
            "You're next"
        )
        XCTAssertEqual(
            QueuePhaseCopy.heroSupport(position: 40, seatSetupStep: nil, status: 1, isLaunching: false),
            "In the queue"
        )
        XCTAssertEqual(
            QueuePhaseCopy.heroSupport(position: nil, seatSetupStep: 2, status: 2, isLaunching: false),
            "Preparing your rig — step 2 of 4"
        )
        XCTAssertEqual(
            QueuePhaseCopy.heroSupport(position: nil, seatSetupStep: nil, status: 3, isLaunching: false),
            "Connecting"
        )
    }

    // MARK: - Session report

    func testSessionScoreLaddersMatchAndroidValues() {
        // Values lifted directly from SessionReport.kt so the two platforms cannot drift.
        XCTAssertEqual(StreamQualityLadder.latencyScore(30), 100)
        XCTAssertEqual(StreamQualityLadder.latencyScore(31), 92)
        XCTAssertEqual(StreamQualityLadder.latencyScore(80), 80)
        XCTAssertEqual(StreamQualityLadder.latencyScore(120), 60)
        XCTAssertEqual(StreamQualityLadder.latencyScore(181), 10)

        XCTAssertEqual(StreamQualityLadder.packetLossScore(0.1), 100)
        XCTAssertEqual(StreamQualityLadder.packetLossScore(0.5), 90)
        XCTAssertEqual(StreamQualityLadder.packetLossScore(1.0), 75)
        XCTAssertEqual(StreamQualityLadder.packetLossScore(2.0), 55)
        XCTAssertEqual(StreamQualityLadder.packetLossScore(6.0), 5)

        XCTAssertEqual(StreamQualityLadder.jitterScore(5), 100)
        XCTAssertEqual(StreamQualityLadder.jitterScore(20), 70)
        XCTAssertEqual(StreamQualityLadder.jitterScore(51), 5)

        XCTAssertEqual(StreamQualityLadder.frameRateScore(60, targetFps: 60), 100)
        XCTAssertEqual(StreamQualityLadder.frameRateScore(57, targetFps: 60), 95)
        XCTAssertEqual(StreamQualityLadder.frameRateScore(48, targetFps: 60), 60)
        XCTAssertEqual(StreamQualityLadder.frameRateScore(30, targetFps: 60), 10)
    }

    func testDecodeScoreCreditsHealthyCadenceOverPipelineLatency() {
        // A hardware decoder that pipelines frames can exceed one display interval of latency
        // while still delivering every frame. Android floors that case; iOS must too.
        let laggy = StreamQualityLadder.decodeScore(20, targetFps: 60, actualFps: nil)
        XCTAssertEqual(laggy, 45)
        XCTAssertEqual(StreamQualityLadder.decodeScore(20, targetFps: 60, actualFps: 60), 75)
        XCTAssertEqual(StreamQualityLadder.decodeScore(20, targetFps: 60, actualFps: 55), 55)
        XCTAssertEqual(StreamQualityLadder.decodeScore(20, targetFps: 60, actualFps: 30), 45)
    }

    func testSessionQualityScoreWeightsAndRatingBands() {
        let perfect = StreamSessionReportAccumulator.qualityScore(
            averagePingMs: 20,
            packetLossPercent: 0.0,
            averageJitterMs: 2,
            averageFps: 60,
            targetFps: 60,
            averageDecodeMs: 4
        )
        XCTAssertEqual(perfect, 100)
        XCTAssertEqual(SessionReportRating.forScore(perfect), .excellent)

        let rough = StreamSessionReportAccumulator.qualityScore(
            averagePingMs: 150,
            packetLossPercent: 3.0,
            averageJitterMs: 35,
            averageFps: 40,
            targetFps: 60,
            averageDecodeMs: 14
        )
        XCTAssertLessThan(rough, 60)
        XCTAssertEqual(SessionReportRating.forScore(rough), .poor)

        // Missing metrics must not be scored as zero — only the captured ones carry weight.
        let latencyOnly = StreamSessionReportAccumulator.qualityScore(
            averagePingMs: 20,
            packetLossPercent: nil,
            averageJitterMs: nil,
            averageFps: nil,
            targetFps: 60,
            averageDecodeMs: nil
        )
        XCTAssertEqual(latencyOnly, 100)

        // Nothing captured at all is explicitly neutral rather than a confident-looking zero.
        XCTAssertEqual(
            StreamSessionReportAccumulator.qualityScore(
                averagePingMs: nil,
                packetLossPercent: nil,
                averageJitterMs: nil,
                averageFps: nil,
                targetFps: 60,
                averageDecodeMs: nil
            ),
            50
        )
    }

    func testAccumulatorProducesNoReportWithoutMeasurements() {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        XCTAssertNil(accumulator.finish())

        // A sample carrying nothing measurable must not count either.
        accumulator.record(StreamRuntimeSample(timestamp: 0, resolution: "1920x1080"))
        XCTAssertNil(accumulator.finish())
    }

    func testAccumulatorPrefersPacketDeltasOverCumulativeRatios() {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        // Twenty clean windows then one bad one: the average must reflect the whole session,
        // not the single spike, but the peak must still record the spike.
        for _ in 0..<20 {
            accumulator.record(
                StreamRuntimeSample(timestamp: 0, pingMs: 20, packetsLostDelta: 0, packetsReceivedDelta: 1_000)
            )
        }
        accumulator.record(
            StreamRuntimeSample(timestamp: 0, pingMs: 20, packetsLostDelta: 100, packetsReceivedDelta: 900)
        )

        let report = try? XCTUnwrap(accumulator.finish())
        XCTAssertNotNil(report)
        guard let report else { return }
        // 100 lost out of 21,000 total.
        XCTAssertEqual(report.packetLossPercent ?? 0, 100.0 / 21_000.0 * 100, accuracy: 0.001)
        XCTAssertEqual(report.peakPacketLossPercent ?? 0, 10.0, accuracy: 0.001)
        XCTAssertFalse(report.limitedData)
    }

    func testSessionReportCountsEachShortSecondAgainstTheFirstStageThatLostFrames() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        func second(received: Int, decoded: Int, displayed: Double, lost: Int = 0) -> StreamRuntimeSample {
            StreamRuntimeSample(timestamp: 0, fps: decoded, receivedFps: received, decodedFps: decoded,
                packetsLostDelta: lost, packetsReceivedDelta: 1_000, displayedFps: displayed,
                freezeDelta: 1, keyframeRequestDelta: 2, resendRequestDelta: 3, framesDroppedDelta: 4,
                renderer: "Metal")
        }
        for _ in 0..<6 { accumulator.record(second(received: 60, decoded: 60, displayed: 60)) }
        // 54 of 60 is still nine tenths: not short.
        accumulator.record(second(received: 54, decoded: 54, displayed: 54))
        // Too few arrived, twice, once with loss. The decoder is not blamed for those.
        accumulator.record(second(received: 40, decoded: 30, displayed: 20, lost: 5))
        accumulator.record(second(received: 40, decoded: 40, displayed: 40))
        // All arrived, the decoder fell behind.
        accumulator.record(second(received: 60, decoded: 45, displayed: 30))
        // All arrived and decoded, the display showed fewer.
        accumulator.record(second(received: 60, decoded: 60, displayed: 48))
        // A sample without frame rates adds its counters but is not a measured second.
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 20, freezeDelta: 1))

        let delivery = try XCTUnwrap(accumulator.finish()?.frameDelivery)
        XCTAssertEqual(delivery.seconds, 11)
        XCTAssertEqual(delivery.steady, 7)
        XCTAssertEqual(delivery.arrivedShort, 2)
        XCTAssertEqual(delivery.arrivedShortWithLoss, 1)
        XCTAssertEqual(delivery.decodeShort, 1)
        XCTAssertEqual(delivery.displayShort, 1)
        XCTAssertEqual(delivery.freezes, 12)
        XCTAssertEqual(delivery.keyframeRequests, 22)
        XCTAssertEqual(delivery.resendRequests, 33)
        XCTAssertEqual(delivery.framesDropped, 44)
        XCTAssertEqual(delivery.renderer, "Metal")
        XCTAssertEqual(try XCTUnwrap(delivery.averageDisplayedFps), (6 * 60 + 54 + 20 + 40 + 30 + 48) / 11.0, accuracy: 0.001)

        // Nothing measured the gaps between frames in that session.
        XCTAssertNil(delivery.arrived)
        XCTAssertNil(delivery.shown)

        // No frame rates at all: the report carries no breakdown.
        let bare = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        bare.record(StreamRuntimeSample(timestamp: 0, pingMs: 20))
        XCTAssertNil(try XCTUnwrap(bare.finish()).frameDelivery)
    }

    func testFrameGapsAreCountedAsStuttersEvenWhenEveryFrameOfTheSecondArrives() throws {
        let meter = NativeStreamFrameCadenceMeter()
        meter.setStreamFrameRate(60)
        // Sixty frames in a second, but one comes 14 ms late and the next catches up.
        var time = 100.0
        meter.observe(time: time)
        for frame in 1...60 {
            time = 100.0 + Double(frame) / 60 + (frame == 30 ? 0.014 : 0)
            meter.observe(time: time, replacedPending: frame == 31)
        }
        let window = meter.drain()
        XCTAssertEqual(window.frames, 60)
        XCTAssertEqual(window.longGaps, 1)
        XCTAssertEqual(window.longestGapMs, 1_000.0 / 60 + 14, accuracy: 0.01)
        XCTAssertEqual(window.replaced, 1)

        // The next window starts empty but still measures from the last frame; a pause of
        // seconds (the menu, a reconnect) is not a stutter.
        meter.observe(time: time + 1.0 / 60)
        meter.observe(time: time + 10)
        let next = meter.drain()
        XCTAssertEqual(next.frames, 1)
        XCTAssertEqual(next.longGaps, 0)
        XCTAssertEqual(next.longestGapMs, 1_000.0 / 60, accuracy: 0.01)

        // The report adds the windows up and keeps the worst gap.
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 20,
            arrivedCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 20, longGaps: 0, replaced: 1),
            shownCadence: NativeStreamFrameCadence(frames: 59, longestGapMs: 34, longGaps: 1, replaced: 0),
            receiveBufferMs: 4))
        accumulator.record(StreamRuntimeSample(timestamp: 1, pingMs: 20,
            arrivedCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 41, longGaps: 2, replaced: 0),
            shownCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 30, longGaps: 2, replaced: 0),
            receiveBufferMs: 8))
        let delivery = try XCTUnwrap(accumulator.finish()?.frameDelivery)
        XCTAssertEqual(delivery.arrived, NativeStreamFrameCadence(frames: 120, longestGapMs: 41, longGaps: 2, replaced: 1))
        XCTAssertEqual(delivery.shown, NativeStreamFrameCadence(frames: 119, longestGapMs: 34, longGaps: 3, replaced: 0))
        XCTAssertEqual(try XCTUnwrap(delivery.averageReceiveBufferMs), 6, accuracy: 0.001)
    }

    func testSessionReportSeparatesStuttersAfterReturningToTheAppAndIgnoresTimeAway() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        func second(_ phase: StreamInterruptionPhase, stutters: Int, replaced: Int = 0) -> StreamRuntimeSample {
            StreamRuntimeSample(timestamp: 0, pingMs: 20,
                arrivedCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 20, longGaps: 0, replaced: replaced),
                shownCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 30, longGaps: stutters, replaced: 0),
                interruption: phase)
        }
        for _ in 0..<3 { accumulator.record(second(.none, stutters: 0)) }
        // Away: every frame is "never shown" while nothing draws. None of it may count.
        for _ in 0..<2 { accumulator.record(second(.away, stutters: 9, replaced: 60)) }
        for _ in 0..<3 { accumulator.record(second(.returned, stutters: 2)) }
        // Away a second time, then back.
        accumulator.record(second(.away, stutters: 9, replaced: 60))
        accumulator.record(second(.returned, stutters: 1))

        let report = try XCTUnwrap(accumulator.finish())
        let all = try XCTUnwrap(report.frameDelivery)
        let after = try XCTUnwrap(report.frameDeliveryAfterReturn)
        XCTAssertEqual(report.timesAway, 2)
        XCTAssertEqual(all.cadenceSeconds, 7)
        XCTAssertEqual(all.shown?.longGaps, 7)
        XCTAssertEqual(all.arrived?.replaced, 0)
        XCTAssertEqual(after.cadenceSeconds, 4)
        XCTAssertEqual(after.shown?.longGaps, 7)
        let serializedDelivery = try XCTUnwrap(
            JSONSerialization.jsonObject(with: JSONEncoder().encode(all)) as? [String: Any]
        )
        XCTAssertEqual(serializedDelivery["pipFrames"] as? Int, 0)
        XCTAssertEqual(serializedDelivery["pipConvertMs"] as? Double, 0)
        XCTAssertEqual(serializedDelivery["pipSecondsInApp"] as? Int, 0)

        // The display clock, the cost of drawing and the network route are carried the same way.
        let clock = NativeStreamFrameCadenceMeter()
        clock.noteTick(time: 10.000, interval: 1.0 / 120)
        clock.noteTick(time: 10.008, interval: 1.0 / 120)
        clock.noteTick(time: 10.030, interval: 1.0 / 120)
        clock.noteDraw(milliseconds: 2)
        clock.noteDraw(milliseconds: 6)
        clock.noteHeldBack()
        let ticked = clock.drain()
        XCTAssertEqual(ticked.ticks, 2)
        XCTAssertEqual(ticked.lateTicks, 1)
        XCTAssertEqual(ticked.longestTickGapMs, 22, accuracy: 0.01)
        XCTAssertEqual(ticked.draws, 2)
        XCTAssertEqual(ticked.drawMs, 8, accuracy: 0.001)
        XCTAssertEqual(ticked.longestDrawMs, 6, accuracy: 0.001)
        XCTAssertEqual(ticked.heldBack, 1)

        let routed = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        for (ping, route, phase) in [(20, "wifi host udp → srflx", StreamInterruptionPhase.none),
                                     (22, "wifi host udp → srflx", .none),
                                     (90, "wifi relay udp → srflx", .returned)] {
            routed.record(StreamRuntimeSample(timestamp: 0, pingMs: ping, shownCadence: ticked, interruption: phase, route: route))
        }
        let routedReport = try XCTUnwrap(routed.finish())
        XCTAssertEqual(routedReport.frameDelivery?.routes, ["wifi host udp → srflx", "wifi relay udp → srflx"])
        XCTAssertEqual(routedReport.frameDelivery?.averagePingMs, 44)
        XCTAssertEqual(routedReport.frameDeliveryAfterReturn?.averagePingMs, 90)
        XCTAssertEqual(routedReport.frameDelivery?.shown?.ticks, 6)
        XCTAssertEqual(routedReport.frameDelivery?.shown?.longestDrawMs ?? 0, 6, accuracy: 0.001)

        // Stutters are also split by latency, whatever set the latency off: once it sits 30 ms
        // above the session's best, those seconds are counted apart.
        let lagging = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        func pinged(_ ping: Int?, stutters: Int) -> StreamRuntimeSample {
            StreamRuntimeSample(timestamp: 0, pingMs: ping,
                arrivedCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 20, longGaps: stutters, replaced: 0),
                shownCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 30, longGaps: stutters, replaced: 0))
        }
        // A slow first reading must not become "raised" before there is a baseline to compare.
        lagging.record(pinged(80, stutters: 1))
        for _ in 0..<12 { lagging.record(pinged(25, stutters: 0)) }
        lagging.record(pinged(54, stutters: 0))
        for _ in 0..<4 { lagging.record(pinged(95, stutters: 3)) }
        // A second without a latency reading stays with the latest one.
        lagging.record(pinged(nil, stutters: 3))
        lagging.record(pinged(26, stutters: 0))
        let laggingReport = try XCTUnwrap(lagging.finish())
        let raised = try XCTUnwrap(laggingReport.frameDeliveryRaisedLatency)
        XCTAssertEqual(raised.cadenceSeconds, 5)
        XCTAssertEqual(raised.shown?.longGaps, 15)
        XCTAssertEqual(raised.averagePingMs, 95)
        XCTAssertEqual(laggingReport.frameDelivery?.cadenceSeconds, 20)
        XCTAssertEqual(laggingReport.frameDelivery?.shown?.longGaps, 16)
        XCTAssertNil(steadyLatencyReport().frameDeliveryRaisedLatency)

        // A session that never left the app has no "after returning" part.
        let steady = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        steady.record(second(.none, stutters: 1))
        let steadyReport = try XCTUnwrap(steady.finish())
        XCTAssertNil(steadyReport.frameDeliveryAfterReturn)
        XCTAssertEqual(steadyReport.timesAway, 0)
    }

    // MARK: Reports sent to this build's own destination

    func testSessionTimelineFoldsALongSessionInsteadOfGrowing() throws {
        var timeline = SessionTimeline()
        for second in 0..<(SessionTimeline.maxRows * 2) {
            timeline.record(StreamRuntimeSample(
                timestamp: 0, pingMs: second == 7 ? 180 : 25, jitterMs: second == 7 ? 0.42 : 0.05,
                receivedFps: second == 9 ? 31 : 60, packetsLostDelta: 1,
                arrivedCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: second == 8 ? 90 : 17, longGaps: 1),
                interruption: second == 6 ? .away : .none, networkSilences: 2
            ), offsetSeconds: second)
        }
        // Folded once on overflow, and the rows after that each cover two readings.
        XCTAssertLessThanOrEqual(timeline.rows.count, SessionTimeline.maxRows)
        XCTAssertEqual(timeline.rows.reduce(0) { $0 + $1.samples }, SessionTimeline.maxRows * 2)
        XCTAssertEqual(timeline.rows.reduce(0) { $0 + $1.packetsLost }, SessionTimeline.maxRows * 2)
        XCTAssertEqual(timeline.rows.reduce(0) { $0 + $1.networkSilences }, SessionTimeline.maxRows * 4)
        // A folded row keeps the worst of what it covers.
        XCTAssertEqual(timeline.rows[3].offsetSeconds, 6)
        XCTAssertEqual(timeline.rows[3].peakPingMs, 180)
        XCTAssertEqual(timeline.rows[3].peakJitterUs, 420)
        XCTAssertEqual(timeline.rows[3].phase, 2)
        XCTAssertEqual(timeline.rows[4].longestDecoderGapMs, 90)
        XCTAssertEqual(timeline.rows[4].lowestReceivedFps, 31)

        let json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(timeline)) as? [String: Any])
        let rows = try XCTUnwrap(json["rows"] as? [[Int]])
        XCTAssertEqual(json["columns"] as? [String], SessionTimelineRow.columns)
        XCTAssertEqual(rows.count, timeline.rows.count)
        XCTAssertTrue(rows.allSatisfy { $0.count == SessionTimelineRow.columns.count })
        XCTAssertEqual(rows[3][SessionTimelineRow.columns.firstIndex(of: "peakPingMs")!], 180)
        // A reading the session never had is -1, not zero.
        XCTAssertEqual(rows[3][SessionTimelineRow.columns.firstIndex(of: "lowestShownFps")!], -1)
    }

    func testReportDestinationNeedsARepositoryAndAToken() {
        XCTAssertEqual(
            ReportDestination.configuration(from: ["OpenNOWReportsRepository": " owner/reports ", "OpenNOWReportsToken": "token"]),
            ReportDestination.Configuration(repository: "owner/reports", token: "token"))
        // An unset build setting arrives as an empty string.
        XCTAssertNil(ReportDestination.configuration(from: ["OpenNOWReportsRepository": "", "OpenNOWReportsToken": ""]))
        XCTAssertNil(ReportDestination.configuration(from: ["OpenNOWReportsRepository": "owner/reports", "OpenNOWReportsToken": ""]))
        XCTAssertNil(ReportDestination.configuration(from: ["OpenNOWReportsToken": "token"]))
        for repository in ["owner", "owner/", "/reports", "owner/reports/extra", "owner/re ports", "owner/reports?x=1"] {
            XCTAssertNil(ReportDestination.configuration(
                from: ["OpenNOWReportsRepository": repository, "OpenNOWReportsToken": "token"]), repository)
        }
    }

    private func inflatedBundle(_ payload: String) throws -> [String: Any] {
        let compressed = try XCTUnwrap(Data(base64Encoded: payload))
        let json = try (compressed as NSData).decompressed(using: .zlib) as Data
        return try XCTUnwrap(JSONSerialization.jsonObject(with: json) as? [String: Any])
    }

    func testReportRequestStartsTheIngestWorkflowWithTheWholeReport() throws {
        var bundle = ReportBundle(kind: .session, app: .init(version: "1.0", build: "42"),
                                  device: .init(model: "iPad16,5", system: "iPadOS 26.1"))
        bundle.report = steadyLatencyReport()
        let request = try ReportDestination.request(
            bundle, id: "abc123def456", configuration: .init(repository: "owner/reports", token: "secret"))

        XCTAssertEqual(request.url?.absoluteString,
                       "https://api.github.com/repos/owner/reports/actions/workflows/ingest.yml/dispatches")
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer secret")
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: XCTUnwrap(request.httpBody)) as? [String: Any])
        XCTAssertEqual(body["ref"] as? String, "main")
        let inputs = try XCTUnwrap(body["inputs"] as? [String: String])
        XCTAssertEqual(inputs["id"], "abc123def456")
        XCTAssertEqual(inputs["kind"], "session")

        let sent = try inflatedBundle(XCTUnwrap(inputs["payload"]))
        XCTAssertEqual(sent["schema"] as? Int, 1)
        XCTAssertEqual((sent["app"] as? [String: String])?["build"], "42")
        XCTAssertEqual((sent["device"] as? [String: String])?["model"], "iPad16,5")
        let report = try XCTUnwrap(sent["report"] as? [String: Any])
        XCTAssertEqual(report["gameTitle"] as? String, "Test Game")
        XCTAssertEqual(report["rating"] as? String, bundle.report?.rating.rawValue)
        XCTAssertNotNil((report["frameDelivery"] as? [String: Any])?["shown"])
        XCTAssertEqual(((report["timeline"] as? [String: Any])?["rows"] as? [[Int]])?.count, 12)
        // The token travels in the header only.
        XCTAssertFalse(String(decoding: try XCTUnwrap(request.httpBody), as: UTF8.self).contains("secret"))
    }

    func testOversizedDiagnosticsAreCutUntilTheReportFits() throws {
        var bundle = ReportBundle(kind: .problem, app: .init(version: "1.0", build: "42"),
                                  device: .init(model: "iPad16,5", system: "iPadOS 26.1"))
        bundle.title = "Stream stutters after returning"
        // Random text does not compress, so this is far over the limit.
        var generator = SystemRandomNumberGenerator()
        let noise = String((0..<400_000).map { _ in Character(UnicodeScalar(UInt8.random(in: 97...122, using: &generator))) })
        bundle.diagnostics = "HEAD" + noise + "TAIL"

        let payload = try ReportDestination.payload(for: bundle)
        XCTAssertLessThanOrEqual(payload.count, ReportDestination.maxPayloadCharacters)
        let sent = try inflatedBundle(payload)
        XCTAssertEqual(sent["title"] as? String, "Stream stutters after returning")
        let diagnostics = try XCTUnwrap(sent["diagnostics"] as? String)
        XCTAssertTrue(diagnostics.hasPrefix("HEAD"))
        XCTAssertTrue(diagnostics.hasSuffix("TAIL"))
        XCTAssertTrue(diagnostics.contains("[cut to fit]"))

        // Small diagnostics are sent whole.
        bundle.diagnostics = "state\nlogs"
        XCTAssertEqual(try inflatedBundle(ReportDestination.payload(for: bundle))["diagnostics"] as? String, "state\nlogs")
    }

    func testProblemReportIsValidatedBeforeItIsSent() {
        func submission(_ description: String) -> BugReportSubmission {
            BugReportSubmission(title: "Stream stutters after returning", description: description, versionName: "1.0",
                                versionCode: "42", reporterId: "br1_" + String(repeating: "a", count: 64),
                                metadata: "{}", attachments: [])
        }
        XCTAssertThrowsError(try BugReportClient.validated(submission("it doesnt work")))
        let accepted = try? BugReportClient.validated(submission(
            "  After switching to another app and coming back the stream stutters every few seconds until I restart it.  "))
        XCTAssertEqual(accepted?.title, "Stream stutters after returning")
        XCTAssertEqual(accepted?.description.hasPrefix("After switching"), true)
    }

    func testSendingSessionReportsIsOffUntilChosen() throws {
        XCTAssertFalse(try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8)).sendSessionReports)
        XCTAssertTrue(try JSONDecoder().decode(AppSettings.self, from: Data(#"{"sendSessionReports":true}"#.utf8))
            .sendSessionReports)
    }

    // MARK: Report and stream sharing the screen

    func testReportRecordsEachReopenWithWhatWasAskedForAndWhatArrived() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 120, resolution: "1600x1200"))
        accumulator.recordReconnect()
        accumulator.recordReopen(
            changeRequested: true, requested: StreamVideoProfile(width: 2048, height: 1536, fps: 120, maxBitrateKbps: 75_000),
            serverRecordResolution: "1600x1200", serverRecordFps: 120)
        // A sample before any frame is decoded only repeats what was asked for.
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 0, resolution: "2048x1536"))
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 118, resolution: "1600x1200"))
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 119, resolution: "1600x1200"))
        let report = try XCTUnwrap(accumulator.finish())
        XCTAssertEqual(report.reopens.count, 1)
        let reopen = try XCTUnwrap(report.reopens.first)
        XCTAssertTrue(reopen.changeRequested)
        XCTAssertEqual(reopen.requestedResolution, "2048x1536")
        XCTAssertEqual(reopen.requestedFps, 120)
        XCTAssertEqual(reopen.serverRecordResolution, "1600x1200")
        XCTAssertEqual(reopen.deliveredResolution, "1600x1200")
        let asked = try XCTUnwrap(report.downgrades.first { $0.title == "Asked for a new resolution mid-session" })
        XCTAssertTrue(asked.detail.contains("2048x1536 at 120 FPS"))
        XCTAssertTrue(asked.detail.contains("decoder received 1600x1200"))
        // The mid-session pick, not the launch request, is what the delivered size is held against.
        let different = try XCTUnwrap(report.downgrades.first { $0.title == "Delivered a different resolution" })
        XCTAssertTrue(different.detail.contains("requested 2048x1536"))
    }

    func testReportCarriesHowFarBehindTheAudioWasEachSecondAndOverall() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 120,
                                               audio: StreamAudioSecond(delayMs: 30)))
        accumulator.record(StreamRuntimeSample(timestamp: 1, pingMs: 25, decodedFps: 120,
                                               audio: StreamAudioSecond(delayMs: 320, starvedMs: 300, lostPackets: 4,
                                                                        deviceRestarts: 1, missedRenderMs: 12)))
        accumulator.record(StreamRuntimeSample(timestamp: 2, pingMs: 25, decodedFps: 120,
                                               audio: StreamAudioSecond(delayMs: 40, trimmedMs: 280, interruptions: 1,
                                                                        overflowDrops: 7)))
        // The WebRTC path has no audio reading; a second without one leaves the figures alone.
        accumulator.record(StreamRuntimeSample(timestamp: 3, pingMs: 25, decodedFps: 120))
        let report = try XCTUnwrap(accumulator.finish())
        XCTAssertEqual(report.audio, SessionAudioPlayout(averageDelayMs: 130, peakDelayMs: 320, starvedMs: 300,
                                                         trimmedMs: 280, deviceRestarts: 1, lostPackets: 4,
                                                         interruptions: 1, missedRenderMs: 12, overflowDrops: 7))

        let json = try JSONSerialization.jsonObject(with: JSONEncoder().encode(report)) as? [String: Any]
        let timeline = try XCTUnwrap(json?["timeline"] as? [String: Any])
        let columns = try XCTUnwrap(timeline["columns"] as? [String])
        let rows = try XCTUnwrap(timeline["rows"] as? [[Int]])
        func column(_ name: String) throws -> [Int] {
            let index = try XCTUnwrap(columns.firstIndex(of: name), name)
            return rows.map { $0[index] }
        }
        XCTAssertEqual(try column("peakAudioDelayMs"), [30, 320, 40, -1])
        XCTAssertEqual(try column("audioStarvedMs"), [0, 300, 0, -1])
        XCTAssertEqual(try column("audioTrimmedMs"), [0, 0, 280, -1])
        XCTAssertEqual(try column("audioLostPackets"), [0, 4, 0, -1])
        XCTAssertEqual(try column("audioDeviceRestarts"), [0, 1, 0, -1])
        XCTAssertEqual(try column("audioMissedRenderMs"), [0, 12, 0, -1])
        XCTAssertEqual(columns.last, "phase")
        XCTAssertNotNil(json?["audio"])
    }

    func testAudioReadingsAreDifferencedFromOneConnectionsRunningTotals() {
        var playout = NvstNativeBundle.AudioPlayout(peakQueuedMs: 18, queuedMs: 10, outputLatencyMs: 6)
        playout.starvedFrames = 4_800        // 100 ms
        playout.trimmedFrames = 47           // under 1 ms
        playout.continuity.restarts = 1
        let first = StreamAudioSecond.totals(of: playout)
        // Nothing before the first reading of a connection: its totals are the change.
        XCTAssertEqual(first.since(nil), first)
        XCTAssertEqual(first.delayMs, 24)
        playout.starvedFrames = 9_600
        playout.trimmedFrames = 95           // 1.98 ms in all: the second reading takes the 1 ms
        let second = StreamAudioSecond.totals(of: playout)
        let change = second.since(first)
        XCTAssertEqual(change.starvedMs, 100)
        XCTAssertEqual(change.trimmedMs, 1)
        XCTAssertEqual(change.deviceRestarts, 0)
        // A new connection starts its totals again; its first reading is the change.
        let reconnected = StreamAudioSecond.totals(of: NvstNativeBundle.AudioPlayout())
        XCTAssertEqual(reconnected.since(second), reconnected)
    }

    func testReportWithoutAudioReadingsLeavesTheAudioSectionOut() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, decodedFps: 120))
        let report = try XCTUnwrap(accumulator.finish())
        XCTAssertNil(report.audio)
    }

    @MainActor
    func testMidSessionResolutionPickReopensTheStreamWithThatSize() {
        var settings = AppSettings.default
        settings.experimentalNativeNVSTEnabled = true
        settings.preferredAspectRatio = "4:3"
        settings.preferredResolution = "1600x1200"
        settings.preferredFPS = 120
        var reopens = 0
        var requested: (String, Int)?
        let coordinator = NativeStreamCoordinator(
            session: Self.makeActiveSession(game: Self.makeGame(title: "Resolution", controls: []), status: 3),
            settings: settings, membershipTier: "ULTIMATE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: { _ in },
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onStreamTermination: { _ in }, onTransportFailure: {},
            onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Test")) }, onClose: {}, onRetry: nil,
            onReopen: { reopens += 1 }, onVideoRequest: { requested = ($0, $1) })
        XCTAssertTrue(coordinator.liveResolutionChangeAvailable)
        XCTAssertTrue(coordinator.liveResolutionChoices.contains("2880x2160"))
        XCTAssertEqual(coordinator.liveFPSChoices, [30, 60, 120])

        // Asking for what is already streaming does nothing; a size the plan lacks is refused.
        coordinator.applyLiveResolution(coordinator.liveStreamResolution, fps: coordinator.liveStreamFPS)
        coordinator.applyLiveResolution("5120x2880", fps: 120)
        XCTAssertEqual(reopens, 0)

        coordinator.applyLiveResolution("2048x1536", fps: 120)
        XCTAssertEqual(reopens, 1)
        XCTAssertEqual(requested?.0, "2048x1536")
        XCTAssertEqual(requested?.1, 120)
    }

    func testAReconnectKeepsTheReportAndCountsIt() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, transportDetail: "loss[events=1]"))
        accumulator.recordReconnect()
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 27, transportDetail: "loss[events=3]"))
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 27))
        let report = try XCTUnwrap(accumulator.finish())
        XCTAssertEqual(report.reconnects, 1)
        XCTAssertEqual(report.sampleCount, 3)
        // The transport's counters are kept as they last stood.
        XCTAssertEqual(report.transportDetail, "loss[events=3]")
    }

    func testReturningCountsAsOneTimeAwayEvenWithNoReadingTakenWhileAway() throws {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25))
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, interruption: .returned))
        accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, interruption: .returned))
        XCTAssertEqual(try XCTUnwrap(accumulator.finish()).timesAway, 1)

        let sampledWhileAway = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        for phase in [StreamInterruptionPhase.none, .away, .away, .returned, .away, .returned] {
            sampledWhileAway.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, interruption: phase))
        }
        XCTAssertEqual(try XCTUnwrap(sampledWhileAway.finish()).timesAway, 2)
    }

    @MainActor
    func testStoreHoldsTheReportBackWhileAStreamReconnects() throws {
        let store = OpenNOWStore()
        store.installDebugSessionReportAfterStreamPreview()
        XCTAssertNotNil(store.streamSession)

        // Closing to reconnect neither ends the report nor shows one.
        store.dismissStreamer(reconnecting: true)
        XCTAssertNil(store.streamSession)
        XCTAssertNil(store.sessionReport)

        // Closing for good does, with the reconnect counted in it.
        store.dismissStreamer()
        XCTAssertEqual(store.sessionReport?.reconnects, 1)
        XCTAssertEqual(store.sessionReport?.sampleCount, 300)
    }

    @MainActor
    func testStreamPresentationWaitsForASheetThatIsAlreadyUp() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let window = UIWindow(windowScene: scene)
        defer {
            window.isHidden = true
            window.rootViewController = nil
            previousKeyWindow?.makeKeyAndVisible()
        }
        let root = UIViewController()
        window.rootViewController = root
        window.makeKeyAndVisible()
        // UIKit refuses a second presentation from the same controller, which used to leave the
        // stream's empty container on screen.
        let sheet = UIViewController()
        root.present(sheet, animated: false)
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertTrue(root.presentedViewController === sheet)

        var dismissals = 0
        let controller = NativeStreamPresentationController(content: AnyView(Color.black))
        controller.onCoverChange = { up in if !up { dismissals += 1 } }
        root.addChild(controller)
        controller.view.frame = root.view.bounds
        root.view.addSubview(controller.view)
        controller.didMove(toParent: root)
        try await Task.sleep(nanoseconds: 600_000_000)
        XCTAssertTrue(root.presentedViewController === controller.host, "The stream goes up once the sheet has left")

        // Taking the stream down reports back only when UIKit has finished, which is when a
        // sheet may be presented again.
        controller.tearDown()
        XCTAssertEqual(dismissals, 0)
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNil(root.presentedViewController)
        XCTAssertEqual(dismissals, 1)
    }

    private func steadyLatencyReport() -> SessionReport {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        for ping in [24, 26, 25, 30, 41, 25, 24, 27, 26, 25, 49, 25] {
            accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: ping,
                shownCadence: NativeStreamFrameCadence(frames: 60, longestGapMs: 20, longGaps: 0, replaced: 0)))
        }
        return accumulator.finish()!
    }

    func testShortSessionsAreMarkedAsLimitedData() {
        let accumulator = StreamSessionReportAccumulator(launchProfile: Self.launchProfile())
        for _ in 0..<3 {
            accumulator.record(StreamRuntimeSample(timestamp: 0, pingMs: 25, fps: 60))
        }
        let report = accumulator.finish()
        XCTAssertEqual(report?.sampleCount, 3)
        XCTAssertEqual(report?.limitedData, true)
        XCTAssertFalse(report?.showsTrendChart ?? true, "A three-point chart is a lie and must be suppressed")
    }

    func testRecommendationsNameTheActualProblem() {
        let cellular = StreamSessionReportAccumulator.buildRecommendations(
            averagePingMs: 120,
            packetLossPercent: 2.5,
            averageJitterMs: 30,
            averageFps: 58,
            averageDecodeMs: nil,
            targetFps: 60,
            targetBitrateKbps: 35_000,
            averageBitrateKbps: 30_000,
            networkKind: .cellular
        )
        XCTAssertTrue(cellular.contains { $0.title.contains("Wi-Fi") })
        XCTAssertTrue(cellular.contains { $0.title.contains("packet loss") })
        XCTAssertTrue(cellular.contains { $0.title.contains("latency") })
        XCTAssertLessThanOrEqual(cellular.count, 4, "The list has to stay short enough to act on")

        let healthy = StreamSessionReportAccumulator.buildRecommendations(
            averagePingMs: 18,
            packetLossPercent: 0.05,
            averageJitterMs: 3,
            averageFps: 60,
            averageDecodeMs: 3,
            targetFps: 60,
            targetBitrateKbps: 35_000,
            averageBitrateKbps: 34_000,
            networkKind: .wifi
        )
        XCTAssertEqual(healthy.count, 1)
        XCTAssertEqual(healthy.first?.kind, .info)
    }

    func testDowngradesNameWhereTheProfileWasReduced() {
        let selected = StreamVideoProfile(width: 2_560, height: 1_440, fps: 120, maxBitrateKbps: 75_000)
        let eligible = StreamVideoProfile(width: 1_920, height: 1_080, fps: 60, maxBitrateKbps: 35_000)
        let findings = StreamSessionReportAccumulator.buildDowngrades(
            launchProfile: StreamReportLaunchProfile(
                gameTitle: "Test",
                selectedProfile: selected,
                eligibleProfile: eligible,
                initialProfile: eligible,
                requestedCodec: "AV1",
                eligibleCodec: "H265",
                hdrRequested: false
            ),
            finalProfile: eligible,
            finalCodec: "H265",
            deliveredResolution: "1920x1080",
            deliveredCodec: "H265",
            recoveryReason: nil
        )
        XCTAssertTrue(findings.contains { $0.title == "Limited by your plan" })
        XCTAssertTrue(findings.contains { $0.title == "Codec changed for this device" })
        // Delivered matches the request, so there must be no spurious "different resolution".
        XCTAssertFalse(findings.contains { $0.title == "Delivered a different resolution" })
    }

    private static func launchProfile(
        target: StreamVideoProfile = StreamVideoProfile(width: 1_920, height: 1_080, fps: 60, maxBitrateKbps: 35_000)
    ) -> StreamReportLaunchProfile {
        StreamReportLaunchProfile(
            gameTitle: "Test Game",
            selectedProfile: target,
            eligibleProfile: target,
            initialProfile: target,
            requestedCodec: "H265",
            eligibleCodec: "H265",
            hdrRequested: false
        )
    }

    private static func makeGame(
        title: String,
        controls: [String],
        sectionId: String? = nil,
        sectionTitle: String? = nil,
        options: [GameLaunchOption]? = nil
    ) -> CloudGame {
        CloudGame(
            id: title.lowercased(),
            title: title,
            genre: "Action",
            platform: "STEAM",
            icon: "",
            imageUrl: nil,
            launchAppId: "1",
            launchOptions: options ?? [GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: controls)],
            uuid: nil,
            summary: nil,
            longDescription: nil,
            publisher: nil,
            developer: nil,
            releaseDate: nil,
            featureLabels: nil,
            tags: nil,
            stores: nil,
            playType: nil,
            membershipTierLabel: nil,
            catalogSectionId: sectionId,
            catalogSectionTitle: sectionTitle,
            contentRatings: nil
        )
    }

    func testContentRatingMetadataUsesOrderedDeduplicatedUnion() {
        XCTAssertEqual(
            GFNContentRatingParser.merging(
                ["ESRB T", "Violence"],
                ["ESRB T", "Users Interact"]
            ),
            ["ESRB T", "Violence", "Users Interact"]
        )
    }

    func testContentRatingsUseCatalogStyleAgeBadgesWithoutLegacySeventeenGate() {
        XCTAssertEqual(GFNContentRatingParser.ageBadge(from: ["ESRB T", "Violence"]), "12+")
        XCTAssertEqual(GFNContentRatingParser.ageBadge(from: ["PEGI 18"]), "18+")
        XCTAssertEqual(GFNContentRatingParser.ageBadge(from: ["USK 6"]), "6+")
        XCTAssertNil(GFNContentRatingParser.ageBadge(from: ["Violence", "Users Interact"]))
    }

    func testArtworkRolesMatchAndroidCatalogDetailsAndQueuePriority() throws {
        let game = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"game","title":"Game","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","imageUrl":"legacy","boxArtUrl":"box","heroImageUrl":"hero","tvBannerUrl":"tv","launchOptions":[]}"#.utf8
            )
        )

        XCTAssertEqual(game.catalogArtworkUrl, "box")
        XCTAssertEqual(game.detailsArtworkUrl, "hero")
        XCTAssertEqual(game.queueArtworkUrl, "tv")
    }

    func testMobileCatalogArtworkRejectsStaleNvidiaBannerLikeAndroid() throws {
        let validBoxArt = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"valid","title":"Valid","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","imageUrl":"https://img.nvidiagrid.net/apps/123/ZZ/GAME_BOX_ART_01_example.jpg","launchOptions":[]}"#.utf8
            )
        )
        let staleBanner = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"stale","title":"Stale","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","imageUrl":"https://img.nvidiagrid.net/apps/123/ZZ/TV_BANNER_01_example.jpg","launchOptions":[]}"#.utf8
            )
        )

        XCTAssertEqual(
            validBoxArt.catalogArtworkUrl,
            "https://img.nvidiagrid.net/apps/123/ZZ/GAME_BOX_ART_01_example.jpg"
        )
        XCTAssertNil(staleBanner.catalogArtworkUrl)
    }

    func testGameDetailsPreferFirstScreenshotLikeAndroid() throws {
        let game = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"game","title":"Game","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","imageUrl":"poster","heroImageUrl":"hero","launchOptions":[],"screenshotUrls":["shot-one","shot-two"]}"#.utf8
            )
        )

        XCTAssertEqual(game.screenshotUrls, ["shot-one", "shot-two"])
        XCTAssertEqual(game.detailsArtworkUrl, "shot-one")
    }

    func testCompletedQueueAdIsRemovedBeforeReturningToQueueScreen() {
        let ad = SessionAdInfo(
            adId: "ad-1",
            state: nil,
            adState: nil,
            adUrl: nil,
            mediaUrl: "https://example.com/ad.mp4",
            adMediaFiles: [],
            clickThroughUrl: nil,
            adLengthInSeconds: 15,
            durationMs: nil,
            title: nil,
            description: nil
        )
        let state = SessionAdState(
            isAdsRequired: true,
            sessionAdsRequired: true,
            isQueuePaused: true,
            gracePeriodSeconds: nil,
            message: nil,
            sessionAds: [ad],
            ads: [ad],
            opportunity: nil,
            serverSentEmptyAds: false
        )

        let updated = removeSessionAdItem(state, adId: ad.adId)
        XCTAssertTrue(sessionAdItems(updated).isEmpty)
        XCTAssertTrue(isSessionAdsRequired(updated))
    }

    func testNvidiaArtworkRequestsAreClampedToTheStoredMasterWidth() {
        let boxArt = "https://img.nvidiagrid.net/apps/101550411/ZZ/GAME_BOX_ART_01_abc.jpg"
        let screenshot = "https://img.nvidiagrid.net/apps/101550411/ZZ/SCREENSHOT_01_abc.jpg"

        // Under the master, the request is the width we will draw.
        XCTAssertEqual(
            optimizedNvidiaArtworkURL(boxArt, targetPixelWidth: 480),
            "\(boxArt);f=webp;w=480"
        )
        // Above it, the CDN would upscale and charge us more bytes than the untouched original,
        // so the request is clamped to what NVIDIA actually stores.
        XCTAssertEqual(
            optimizedNvidiaArtworkURL(boxArt, targetPixelWidth: 1_600),
            "\(boxArt);f=webp;w=628"
        )
        XCTAssertEqual(
            optimizedNvidiaArtworkURL(screenshot, targetPixelWidth: 4_096),
            "\(screenshot);f=webp;w=1920"
        )

        // Existing sizing parameters are replaced, not appended to.
        XCTAssertEqual(
            optimizedNvidiaArtworkURL("\(boxArt);f=jpeg;w=4096;dpr=2", targetPixelWidth: 400),
            "\(boxArt);f=webp;w=400"
        )

        // Sizing travels as path parameters. Appending them after a query string would leave the
        // CDN serving the full-size master while the URL claimed otherwise.
        XCTAssertEqual(
            optimizedNvidiaArtworkURL("\(boxArt)?sig=abc", targetPixelWidth: 320),
            "\(boxArt);f=webp;w=320?sig=abc"
        )

        // Anything we have not measured is left exactly as it came.
        XCTAssertEqual(
            optimizedNvidiaArtworkURL("https://cdn.example.com/box.jpg", targetPixelWidth: 800),
            "https://cdn.example.com/box.jpg"
        )
        XCTAssertEqual(
            optimizedNvidiaArtworkURL(
                "https://img.nvidiagrid.net/apps/101550411/ZZ/MYSTERY_ART_01_abc.jpg",
                targetPixelWidth: 800
            ),
            "https://img.nvidiagrid.net/apps/101550411/ZZ/MYSTERY_ART_01_abc.jpg"
        )
    }

    func testArtworkRequestWidthFollowsTheCardWidthNotItsLongestEdge() {
        // Box art is portrait. Sizing the request by the longest edge asks the CDN for a third
        // more pixels than a poster can ever show.
        let poster = CGSize(width: 180, height: 600)
        let scale = UIScreen.main.scale
        XCTAssertEqual(
            imageRequestWidth(for: poster),
            normalizedImageTargetPixelSize(Int(ceil(180 * scale)))
        )
        XCTAssertLessThan(imageRequestWidth(for: poster), imageTargetPixelSize(for: poster))
        // Degenerate sizes fall back rather than producing a zero-width request.
        XCTAssertEqual(imageRequestWidth(for: .zero), 480)
    }

    func testCatalogSearchMatchesAllTermsAcrossMetadataLikeAndroid() throws {
        let game = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"game","title":"Cyber Adventure","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","launchOptions":[],"publisher":"Cloud Studio","tags":["Open World"]}"#.utf8
            )
        )

        XCTAssertTrue(gameMatchesCatalogSearch(game, query: "cyber world"))
        XCTAssertTrue(gameMatchesCatalogSearch(game, query: "cloud action"))
        XCTAssertFalse(gameMatchesCatalogSearch(game, query: "cyber racing"))
    }

    func testPosterScaleUsesLatestAndroidRange() {
        var settings = AppSettings.default
        settings.posterSizeScale = 2
        settings.normalizeStreamDefaults()
        XCTAssertEqual(settings.posterSizeScale, 1.4)
    }

    func testArtworkTargetSizeUsesStableCacheBuckets() {
        XCTAssertEqual(normalizedImageTargetPixelSize(1), 160)
        XCTAssertEqual(normalizedImageTargetPixelSize(161), 320)
        XCTAssertEqual(normalizedImageTargetPixelSize(319), 320)
        XCTAssertEqual(normalizedImageTargetPixelSize(960), 960)
    }

    func testPersistedBitrateIsNormalizedToNearestMenuPreset() {
        var settings = AppSettings.default
        settings.maxBitrateMbps = 150
        settings.normalizeStreamDefaults()
        XCTAssertEqual(settings.maxBitrateMbps, 100)

        settings.maxBitrateMbps = 73
        settings.normalizeStreamDefaults()
        XCTAssertEqual(settings.maxBitrateMbps, 75)
    }

    func testPrintedWasteEqualScoresPreferLowerPingLikeAndroid() {
        let highPing = PrintedWasteZone(
            id: "high-ping",
            region: "US",
            queuePosition: 1,
            etaMs: nil,
            zoneUrl: "https://high-ping.example",
            pingMs: 2,
            isMeasuring: false,
            regionSuffix: "east"
        )
        let lowPing = PrintedWasteZone(
            id: "low-ping",
            region: "US",
            queuePosition: 4,
            etaMs: nil,
            zoneUrl: "https://low-ping.example",
            pingMs: 1,
            isMeasuring: false,
            regionSuffix: "west"
        )
        let normalizationAnchor = PrintedWasteZone(
            id: "anchor",
            region: "US",
            queuePosition: 4,
            etaMs: nil,
            zoneUrl: "https://anchor.example",
            pingMs: 4,
            isMeasuring: false,
            regionSuffix: "central"
        )

        XCTAssertEqual(
            recommendedPrintedWasteZone(in: [highPing, lowPing, normalizationAnchor])?.id,
            lowPing.id
        )
    }

    func testStableCatalogIdentityDeduplicatesLauncherVariants() throws {
        let first = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"shared-app:steam","title":"Game","genre":"Action","platform":"Steam","icon":"gamecontroller.fill","launchOptions":[],"uuid":"shared-app"}"#.utf8
            )
        )
        let second = try JSONDecoder().decode(
            CloudGame.self,
            from: Data(
                #"{"id":"shared-app:epic","title":"Game","genre":"Action","platform":"Epic","icon":"gamecontroller.fill","launchOptions":[],"uuid":"SHARED-APP"}"#.utf8
            )
        )

        XCTAssertEqual(catalogStableGameKey(first), catalogStableGameKey(second))
    }

    func testDiagnosticsStrictlyRedactsCredentialsAndIdentifiers() throws {
        let payload = #"{"requestStatus":{"statusCode":500,"statusDescription":"internal_server_error"},"access_token":"secret-access-token","refresh_token":"secret-refresh-token","email":"person@example.com","sessionId":"c49ec342-4c25-4e0a-9416-9c82e2f53233","serverIp":"203.0.113.42"}"#
        let redacted = DiagnosticsSanitizer.redactedBody(
            Data(payload.utf8),
            headers: ["Content-Type": "application/json"]
        )

        XCTAssertTrue(redacted.contains("internal_server_error"))
        XCTAssertTrue(redacted.contains("500"))
        XCTAssertFalse(redacted.contains("secret-access-token"))
        XCTAssertFalse(redacted.contains("secret-refresh-token"))
        XCTAssertFalse(redacted.contains("person@example.com"))
        XCTAssertFalse(redacted.contains("c49ec342-4c25-4e0a-9416-9c82e2f53233"))
        XCTAssertFalse(redacted.contains("203.0.113.42"))
        XCTAssertFalse(
            DiagnosticsSanitizer.sanitize(#"lastError={"access_token":"short-secret"}"#)
                .contains("short-secret")
        )
    }

    func testDiagnosticsHeadersKeepUsefulMetadataWithoutSecrets() {
        let redacted = DiagnosticsSanitizer.redactedHeaders([
            "Authorization": "GFNJWT super-secret-token",
            "x-device-id": "device-12345",
            "Content-Type": "application/json",
            "x-request-id": "request-67890"
        ])

        XCTAssertTrue(redacted.contains("Content-Type: application/json"))
        XCTAssertFalse(redacted.contains("super-secret-token"))
        XCTAssertFalse(redacted.contains("device-12345"))
        XCTAssertFalse(redacted.contains("request-67890"))
        XCTAssertTrue(redacted.contains("[ID:"))
    }

    func testDiagnosticsPreserveTimestampsAndVersionsWhileRedactingNetworkAddresses() {
        let redacted = DiagnosticsSanitizer.sanitize(
            """
            generatedAt=2026-07-13T10:31:22.768Z
            nv-client-version: 2.0.0.0
            User-Agent: Chrome/131.0.0.0 GFN-PC/2.0.0.0
            serverIp=203.0.113.42 url=https://198.51.100.5/path ipv6=2001:db8::1
            """
        )

        XCTAssertTrue(redacted.contains("2026-07-13T10:31:22.768Z"))
        XCTAssertTrue(redacted.contains("nv-client-version: 2.0.0.0"))
        XCTAssertTrue(redacted.contains("Chrome/131.0.0.0"))
        XCTAssertTrue(redacted.contains("GFN-PC/2.0.0.0"))
        XCTAssertFalse(redacted.contains("203.0.113.42"))
        XCTAssertFalse(redacted.contains("198.51.100.5"))
        XCTAssertFalse(redacted.contains("2001:db8::1"))
    }

    func testPlaybackAudioPolicyNeverUsesCallAudio() {
        XCTAssertEqual(NativeStreamAudioSessionPolicy.category(enableMic: false), .playback)
        XCTAssertEqual(NativeStreamAudioSessionPolicy.mode(enableMic: false), .moviePlayback)
        XCTAssertEqual(
            NativeStreamAudioSessionPolicy.options(enableMic: false),
            []
        )
    }

    func testOAuthCompletionGateAllowsOnlyOneContinuationResume() {
        let gate = OAuthCompletionGate()

        XCTAssertTrue(gate.claim())
        XCTAssertFalse(gate.claim())
        XCTAssertFalse(gate.claim())
    }

    func testNewGamesHeroUsesProviderOrderDeduplicatesAndExcludesPersonalRows() {
        let weeklyID = "section-cbc43218-6ad6-4ff3-8538-bc84f90c796c-week-34"
        let first = Self.makeGame(title: "First", controls: [], sectionTitle: "GFN Thursday")
        let duplicate = Self.makeGame(title: "First", controls: [], sectionId: weeklyID)
        let second = Self.makeGame(title: "Second", controls: [], sectionId: weeklyID)
        let unrelated = Self.makeGame(title: "Recent-ish", controls: [], sectionTitle: "Recently updated")

        let result = newlyAddedStoreHeroGames(
            games: [unrelated, first, duplicate, second],
            excludedGameKeys: [catalogStableGameKey(first)]
        )

        XCTAssertEqual(result.map(\.title), ["Second"])
    }

    func testNewGamesHeroFallsBackToWeeklyListWhenEveryPageIsInPersonalRows() {
        let first = Self.makeGame(title: "First", controls: [], sectionTitle: "GFN Thursday")
        let second = Self.makeGame(title: "Second", controls: [], sectionTitle: "GFN Thursday")

        let result = newlyAddedStoreHeroGames(
            games: [first, second],
            excludedGameKeys: [catalogStableGameKey(first), catalogStableGameKey(second)]
        )

        XCTAssertEqual(result.map(\.title), ["First", "Second"])
    }

    func testIOS26UsesFilteredRendererWithoutRequiringSharpeningToggle() {
        XCTAssertTrue(
            nativeStreamShouldUseFilteredRenderer(
                osMajorVersion: 26,
                videoCodec: .h264,
                streamSharpeningEnabled: false,
                isSimulator: false
            )
        )
        XCTAssertFalse(
            nativeStreamShouldUseFilteredRenderer(
                osMajorVersion: 25,
                videoCodec: .h264,
                streamSharpeningEnabled: false,
                isSimulator: false
            )
        )
        XCTAssertTrue(
            nativeStreamShouldUseFilteredRenderer(
                osMajorVersion: 25,
                videoCodec: .h264,
                streamSharpeningEnabled: true,
                isSimulator: false
            )
        )
    }

    func testHEVCUsesFilteredRendererOnIOS18WithoutSharpening() {
        XCTAssertTrue(nativeStreamShouldUseFilteredRenderer(
            osMajorVersion: 18, videoCodec: .h265,
            streamSharpeningEnabled: false, isSimulator: false
        ))
        XCTAssertTrue(nativeStreamShouldUseFilteredRenderer(
            osMajorVersion: 18, videoCodec: .h265,
            streamSharpeningEnabled: true, isSimulator: false
        ))
        for codec in [NativeStreamVideoCodec.h264, .av1] {
            XCTAssertFalse(nativeStreamShouldUseFilteredRenderer(
                osMajorVersion: 18, videoCodec: codec,
                streamSharpeningEnabled: false, isSimulator: false
            ))
        }
    }

    func testNativeStreamTransportRecoveryMatchesAndroidMobileTiming() {
        XCTAssertEqual(NativeStreamTransportPolicy.offerTimeout, 12)
        XCTAssertEqual(NativeStreamTransportPolicy.iceDisconnectedGrace, 3.5)
        XCTAssertTrue(NativeStreamTransportPolicy.allowsTCPCandidates)

        var watchdog = NativeStreamLivenessWatchdog()
        watchdog.markConnected(now: 0)

        XCTAssertEqual(
            watchdog.observe(now: 1.9, bytesReceived: 0, framesDecoded: 0, connected: true),
            .none
        )
        XCTAssertEqual(
            watchdog.observe(now: 2, bytesReceived: 0, framesDecoded: 0, connected: true),
            .requestKeyframe(stalledFor: 2, attempt: 1)
        )
        XCTAssertEqual(
            watchdog.observe(now: 3.9, bytesReceived: 0, framesDecoded: 0, connected: true),
            .none
        )
        XCTAssertEqual(
            watchdog.observe(now: 4, bytesReceived: 0, framesDecoded: 0, connected: true),
            .requestKeyframe(stalledFor: 4, attempt: 2)
        )
        XCTAssertEqual(
            watchdog.observe(now: 10, bytesReceived: 0, framesDecoded: 0, connected: true),
            .restartTransport(stalledFor: 10)
        )
    }

    func testNativeStreamLivenessProgressAndDisconnectResetRecoveryWindow() {
        var watchdog = NativeStreamLivenessWatchdog()
        watchdog.markConnected(now: 0)

        XCTAssertEqual(
            watchdog.observe(now: 5, bytesReceived: 100, framesDecoded: 1, connected: true),
            .none
        )
        XCTAssertEqual(
            watchdog.observe(now: 6.9, bytesReceived: 100, framesDecoded: 1, connected: true),
            .none
        )
        XCTAssertEqual(
            watchdog.observe(now: 7, bytesReceived: 100, framesDecoded: 1, connected: true),
            .requestKeyframe(stalledFor: 2, attempt: 1)
        )
        XCTAssertEqual(
            watchdog.observe(now: 7.5, bytesReceived: 100, framesDecoded: 1, connected: false),
            .none
        )

        watchdog.markConnected(now: 20)
        XCTAssertEqual(
            watchdog.observe(now: 21.9, bytesReceived: 0, framesDecoded: 0, connected: true),
            .none
        )
        XCTAssertEqual(
            watchdog.observe(now: 22, bytesReceived: 0, framesDecoded: 0, connected: true),
            .requestKeyframe(stalledFor: 2, attempt: 1)
        )
    }

    func testNativeStreamRecoveryBudgetResetsOnlyAfterThreeConsecutiveProgressSamples() {
        var tracker = NativeStreamRecoveryProgressTracker()

        XCTAssertFalse(tracker.observe(progressed: true))
        XCTAssertFalse(tracker.observe(progressed: false))
        XCTAssertFalse(tracker.observe(progressed: true))
        XCTAssertFalse(tracker.observe(progressed: true))
        XCTAssertTrue(tracker.observe(progressed: true))
        XCTAssertFalse(tracker.observe(progressed: true))
    }

    func testQueuePollingUsesValidatedControlHostRatherThanMediaHost() {
        let game = Self.makeGame(title: "Queue Test", controls: [])
        var session = ActiveSession(
            id: "session", game: game, startedAt: .now, status: 1, queuePosition: 9,
            seatSetupStep: nil, serverIp: "media.example.invalid", mediaIp: nil, mediaPort: 0,
            signalingServer: nil, signalingUrl: nil, iceServers: [], zone: "NP-PDX-01",
            streamingBaseUrl: "https://np-pdx-01.cloudmatchbeta.nvidiagrid.net",
            clientId: "client", deviceId: "device", adState: nil
        )
        session.sessionControlBaseUrl = SessionControlRouting.baseURL(
            host: "np-ams-01.cloudmatchbeta.nvidiagrid.net", port: 443)
        XCTAssertEqual(SessionControlRouting.pollBase(for: session),
            "https://np-ams-01.cloudmatchbeta.nvidiagrid.net")
        session.sessionControlBaseUrl = nil
        XCTAssertEqual(SessionControlRouting.pollBase(for: session), session.streamingBaseUrl)
        XCTAssertNil(SessionControlRouting.baseURL(host: "media.example.invalid", port: 443))
        XCTAssertNil(SessionControlRouting.baseURL(host: "np-ams-01.cloudmatchbeta.nvidiagrid.net", port: 8443))
        XCTAssertNil(SessionControlRouting.baseURL(host: "np-ams-01.cloudmatchbeta.nvidiagrid.net.attacker.test", port: 443))
    }

    private func queueFixture() -> ActiveSession {
        ActiveSession(id: "queue", game: Self.makeGame(title: "Queue Test", controls: []),
            startedAt: .now, status: 1, queuePosition: 1, seatSetupStep: nil,
            serverIp: nil, mediaIp: nil, mediaPort: 0, signalingServer: nil,
            signalingUrl: nil, iceServers: [], zone: "NP-PDX-01",
            streamingBaseUrl: "https://us-west.cloudmatchbeta.nvidiagrid.net",
            clientId: "client", deviceId: "device", adState: nil)
    }

    func testPartialPollRetainsAssignedControlRouteThroughReadyTransition() {
        var previous = queueFixture()
        previous.sessionControlBaseUrl = "https://np-pdx-01.cloudmatchbeta.nvidiagrid.net"
        var next = previous
        next.sessionControlBaseUrl = nil
        for status in [1, 2, 3] {
            next.status = status
            let merged = mergeQueueSessionState(previous: previous, next: next)
            XCTAssertEqual(SessionControlRouting.pollBase(for: merged), previous.sessionControlBaseUrl)
        }
        next.sessionControlBaseUrl = "https://np-ams-01.cloudmatchbeta.nvidiagrid.net"
        XCTAssertEqual(mergeQueueSessionState(previous: previous, next: next).sessionControlBaseUrl,
                       next.sessionControlBaseUrl)
    }

    func testReadyAllocationHydratesFromRigWithoutRedirectingQueuedPolls() {
        var session = queueFixture()
        session.serverIp = "203.0.113.24"
        XCTAssertNil(SessionControlRouting.readyDetailsBase(for: session))
        session.status = 2
        XCTAssertEqual(SessionControlRouting.readyDetailsBase(for: session), "https://203.0.113.24")
        session.status = 3
        XCTAssertEqual(SessionControlRouting.readyDetailsBase(for: session), "https://203.0.113.24")
        session.serverIp = "np-pdx-01.cloudmatchbeta.nvidiagrid.net"
        XCTAssertNil(SessionControlRouting.readyDetailsBase(for: session))
    }

    func testNextInQueueAndMissingSetupMetadataDoNotStartSetupTimeout() {
        var session = queueFixture()
        XCTAssertTrue(QueueSessionPhase.isQueued(session))
        XCTAssertFalse(QueueSessionPhase.isSettingUp(session))
        session.queuePosition = nil
        XCTAssertFalse(QueueSessionPhase.isSettingUp(session))
        session.seatSetupStep = 1
        XCTAssertTrue(QueueSessionPhase.isQueued(session))
        XCTAssertFalse(QueueSessionPhase.isSettingUp(session))
        session.seatSetupStep = 3
        XCTAssertTrue(QueueSessionPhase.isSettingUp(session))
        session.status = 2
        XCTAssertFalse(QueueSessionPhase.isSettingUp(session))
    }

    func testLibraryQueryUsesOwnedVariantFilterAndRegistryMissDetectionIsSpecific() throws {
        let encoded = try JSONSerialization.data(withJSONObject: CatalogQueryPolicy.libraryFilter, options: .sortedKeys)
        XCTAssertEqual(String(decoding: encoded, as: UTF8.self),
                       #"{"variants":{"gfn":{"library":{"status":{"notEquals":"NOT_OWNED"}}}}}"#)
        XCTAssertTrue(CatalogQueryPolicy.isRegistryMiss(#"{"errors":[{"message":"PersistedQueryNotFound"}]}"#))
        XCTAssertTrue(CatalogQueryPolicy.isRegistryMiss("PERSISTED_QUERY_NOT_FOUND"))
        XCTAssertFalse(CatalogQueryPolicy.isRegistryMiss("Unauthorized"))
    }

    func testAbandonedQueueIsTerminalEvenWhenProviderReturnsHTTP503() {
        XCTAssertTrue(CloudMatchQueueStatus.isAbandoned(["statusCode": 69]))
        XCTAssertTrue(CloudMatchQueueStatus.isAbandoned(["statusDescription": "SESSION_REQUEST_IN_QUEUE_ABANDONED"]))
        XCTAssertTrue(CloudMatchQueueStatus.isAbandoned(["unifiedErrorCode": "4A8C300F"]))
        XCTAssertFalse(CloudMatchQueueStatus.isAbandoned(["statusCode": 1]))
    }

    func testSavedBrowserTokensDecodeWithoutDeviceClientId() throws {
        let json = Data(#"{"accessToken":"access","expiresAt":123,"clientToken":null,"clientTokenExpiresAt":null,"idToken":null,"refreshToken":null}"#.utf8)
        let tokens = try JSONDecoder().decode(AuthTokens.self, from: json)
        XCTAssertNil(tokens.authClientId)
    }

    func testDLSSOverridesRoundTripAndRespectMembership() throws {
        let old = try JSONDecoder().decode(AppSettings.self, from: Data("{}".utf8))
        XCTAssertEqual(old.dlssOverrides, DLSSOverrides())
        let entitlement = DLSSOverrideEntitlements(subscription: ["features": ["features": [
            ["key": "SUPPORTED_DLSS_OVERRIDE_SR", "textValue": "true"],
            ["key": "SUPPORTED_DLSS_OVERRIDE_FG", "textValue": "true"],
            ["key": "SUPPORTED_DLSS_OVERRIDE_RR", "textValue": "true"],
            ["key": "SUPPORTED_DLSS_FG_MULTIPLIERS", "textValue": #"[{"value":"3X","isEntitled":true},{"value":"4X","isEntitled":false},{"value":"5X","isEntitled":true}]"#]
        ]]])
        XCTAssertEqual(entitlement.dynamicMultipliers, [3])
        XCTAssertNil(old.dlssOverrides.sessionRequest(entitlements: entitlement))

        var settings = old
        settings.dlssOverrides.srModel = 14
        settings.dlssOverrides.srMode = DLSSOverrides.SuperResolutionMode.custom.rawValue
        settings.dlssOverrides.srScale = 72
        settings.dlssOverrides.fgModel = 2
        settings.dlssOverrides.fgMode = 1
        settings.dlssOverrides.fgMultiplier = 4
        settings.dlssOverrides.rrModel = 5
        let reloaded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(reloaded.dlssOverrides, settings.dlssOverrides)
        XCTAssertEqual(StreamSettingsResolver.sessionSignature(for: old),
                       StreamSettingsResolver.sessionSignature(for: reloaded))
        XCTAssertNil(reloaded.dlssOverrides.sessionRequest(entitlements: nil))
        XCTAssertEqual(reloaded.dlssOverrides.sessionRequest(entitlements: entitlement), [
            "srMode": 6, "srModel": 14, "srScale": 72, "rrModel": 5,
            "fgMode": 1, "fgModel": 2, "fgMultiplier": 3
        ])

        settings.dlssOverrides.srScale = 20
        settings.dlssOverrides.fgMode = 0
        let modelOnly = settings.dlssOverrides.sessionRequest(entitlements: entitlement)
        XCTAssertEqual(modelOnly?["srScale"], 33)
        XCTAssertEqual(modelOnly?["fgModel"], 2)
        XCTAssertNil(modelOnly?["fgMultiplier"])
    }

    func testSessionProxyRequiresAValidEndpoint() {
        XCTAssertEqual(SessionProxyConfiguration.parse(" https://proxy.example:8443/ "),
                       .init(host: "proxy.example", port: 8443))
        XCTAssertEqual(SessionProxyConfiguration.parse("http://proxy.example")?.port, 80)
        XCTAssertEqual(SessionProxyConfiguration.parse("https://proxy.example")?.port, 443)
        for input in ["", "example.com", "https://", "socks://proxy.example", "https://proxy.example:0",
                      "http://proxy.example:70000", "https://user:pass@proxy.example", "https://proxy.example/path"] {
            XCTAssertNil(SessionProxyConfiguration.parse(input), input)
        }
    }

    func testRestoredResolutionWithOversizedDimensionsFallsBackWithoutOverflow() {
        let invalid = "\(Int.max)x3000"
        let expected = StreamSettingsResolver.normalizedResolution("1920x1080", aspectRatio: "16:9", maxPlan: .free)
        XCTAssertEqual(
            StreamSettingsResolver.normalizedResolution(invalid, aspectRatio: "16:9", maxPlan: .free),
            expected
        )
        XCTAssertNil(StreamSettingsResolver.externalResolutionChoice(invalid))
        for unusable in ["1x1", "1921x1081", "638x360"] {
            XCTAssertNil(StreamSettingsResolver.externalResolutionChoice(unusable), unusable)
        }
        XCTAssertEqual(StreamSettingsResolver.externalResolutionChoice("2000x1200")?.value, "2000x1200")
    }

    func testOpeningHUDReleasesVirtualInputWithoutDisconnectingTheController() throws {
        let bridge = NativeStreamInputBridge()
        bridge.configure(protocolVersion: 2, partiallyReliableGamepadMask: 0)
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        bridge.setVirtualControllerEnabled(true)
        // The last eight bytes contain a fresh timestamp on every packet.
        let neutral = try XCTUnwrap(sink.reliablePackets.last).prefix(30)
        bridge.setVirtualButton(.a, pressed: true)
        bridge.setVirtualStick(.left, x: 0.5, y: 0)
        XCTAssertNotEqual(sink.reliablePackets.last?.prefix(30), neutral)

        bridge.setControllerHUDActive(true)
        XCTAssertEqual(sink.reliablePackets.last?.prefix(30), neutral)
        bridge.setVirtualButton(.b, pressed: true)
        bridge.setVirtualStick(.right, x: 0.5, y: 0)
        bridge.setControllerHUDActive(false)
        XCTAssertEqual(sink.reliablePackets.last?.prefix(30), neutral)

        bridge.setVirtualButton(.a, pressed: true)
        XCTAssertNotEqual(sink.reliablePackets.last?.prefix(30), neutral)
        bridge.setVirtualControllerEnabled(false)
    }

    func testControllerSkinPreservesLegacyPresetAppearanceAndPersistsOverrides() throws {
        let legacy = Data(#"{"controllerPreset":"xbox","style":"solid","joystickDeadZone":0.12}"#.utf8)
        var settings = try JSONDecoder().decode(TouchSettings.self, from: legacy)
        XCTAssertEqual(settings.controllerSkin, .outline)
        XCTAssertEqual(settings.skinTint, .skinDefault)
        XCTAssertEqual(settings.buttonFillOpacity, 1)
        XCTAssertEqual(settings.stickKnobScale, 1)
        XCTAssertTrue(settings.showsButtonLabels)

        settings.controllerSkin = .neon
        settings.skinTint = .magenta
        settings.buttonFillOpacity = -5
        settings.stickKnobScale = 3
        settings.showsButtonLabels = false
        let data = try JSONEncoder().encode(settings)
        let restored = try JSONDecoder().decode(TouchSettings.self, from: data)
        XCTAssertEqual(restored.controllerSkin, .neon)
        XCTAssertEqual(restored.skinTint, .magenta)
        XCTAssertEqual(restored.buttonFillOpacity, 0)
        XCTAssertEqual(restored.stickKnobScale, 1.4)
        XCTAssertFalse(restored.showsButtonLabels)
        XCTAssertEqual(restored.controllerPreset, .xbox)
        XCTAssertEqual(restored.joystickDeadZone, 0.12)
    }

    func testLibrarySyncRequiresANewerSuccessfulSnapshot() {
        func steam(_ date: String, state: String = "SYNC_SUCCESS", syncCapability: Bool? = nil) -> AccountConnector {
            AccountConnector(store: "STEAM", label: "Steam", supported: true, required: false,
                userDisplayName: nil, userIdentifier: nil, expiresInSeconds: nil, syncedGameCount: nil,
                syncState: state, syncDate: date, librarySyncSupported: syncCapability, hasLinkedStoreEntry: true)
        }

        let previous = steam("2026-12-06T10:00:00Z")
        XCTAssertTrue(previous.canSyncLibrary)
        XCTAssertFalse(steam("2026-12-06T10:00:00Z", syncCapability: false).canSyncLibrary)
        XCTAssertFalse(steam("2026-12-06T10:00:00.000Z").librarySyncFinished(since: previous))
        XCTAssertFalse(steam("2026-12-06T10:00:01Z", state: "SYNCING").librarySyncFinished(since: previous))
        XCTAssertTrue(steam("2026-12-06T10:00:01.500Z").librarySyncFinished(since: previous))
    }

    @MainActor
    func testLegacyQueueLayoutAtCompactWidths() throws {
        for phase in [QueueActivityAttributes.ContentState.Phase.queued, .waiting, .ready] {
            let state = QueueActivityAttributes.ContentState(
                phase: phase, headline: "Session status", detail: "Cloud session",
                queueLabel: "Queue", queuePosition: 1234, progress: phase == .queued ? 0.25 : nil,
                waitStartedAt: Date().addingTimeInterval(-60)
            )
            for size in [DynamicTypeSize.large, .accessibility1] {
                let card = LegacyQueueActivityView(
                    attributes: QueueActivityAttributes(sessionId: "test", gameTitle: "Long game title for a small screen", storeName: "Steam"),
                    presentation: .init(state: state, isStale: false)
                )
                .environment(\.dynamicTypeSize, size)
                .padding(.horizontal, 18)
                .padding(.vertical, 15)
                .frame(width: 320)
                let image = try XCTUnwrap(ImageRenderer(content: card).uiImage)
                XCTAssertEqual(image.size.width, 320)
                XCTAssertGreaterThan(image.size.height, 30)
            }
        }
    }

    func testLinkVideoOptionsApplyToOneSessionAndRespectProfileLimits() throws {
        var saved = AppSettings.default
        saved.gameLanguage = "pt_PT"
        saved.maxBitrateMbps = 50
        let options = try XCTUnwrap(DeepLinkStreamOverride(query: [
            "resolution": " 2560X1440 ", "fps": " 90 ", "bitrate": "42", "codec": "HEVC", "hdr": "on"
        ]))
        let launch = options.applied(to: saved, hdrAvailable: true)
        XCTAssertEqual(launch.streamPreset, .custom)
        XCTAssertEqual(launch.gameLanguage, "pt_PT")
        XCTAssertEqual(launch.preferredCodec, "H265")
        XCTAssertTrue(launch.hdrEnabled)
        XCTAssertEqual(StreamSettingsResolver.colorQuality(for: launch), .tenBit420)
        let ultimate = deterministicProfile(for: launch, membershipTier: "ULTIMATE")
        XCTAssertEqual(ultimate.resolutionString, "2560x1440")
        XCTAssertEqual(ultimate.fps, 90)
        // The fork offers bitrates in steps, so a link's value lands on the nearest one.
        XCTAssertEqual(ultimate.maxBitrateKbps, 40_000)
        let free = deterministicProfile(for: launch, membershipTier: "FREE")
        XCTAssertNotEqual(free.resolutionString, "2560x1440")
        XCTAssertEqual(free.fps, 60)
        XCTAssertFalse(options.applied(to: saved, hdrAvailable: false).hdrEnabled)
        XCTAssertEqual(saved.maxBitrateMbps, 50)
        XCTAssertFalse(saved.hdrEnabled)
    }

    func testInvalidExternalVideoOptionsLeaveSavedValuesAndExplicitSDRDisablesHDR() throws {
        XCTAssertNil(DeepLinkStreamOverride(query: [
            "resolution": "9223372036854775807x4320", "fps": "360", "bitrate": "251", "codec": "unknown", "hdr": "maybe"
        ]))
        var saved = AppSettings.default
        saved.hdrEnabled = true
        let mixed = try XCTUnwrap(DeepLinkStreamOverride(query: [
            "resolution": "1920x1000", "fps": "-60", "bitrate": "invalid", "hdr": "off"
        ]))
        let launch = mixed.applied(to: saved, hdrAvailable: false)
        XCTAssertFalse(launch.hdrEnabled)
        XCTAssertEqual(launch.preferredFPS, saved.preferredFPS)
        XCTAssertEqual(launch.maxBitrateMbps, saved.maxBitrateMbps)
        XCTAssertEqual(launch.preferredResolution, "1920x1000")
    }

    func testAbsoluteFingerMouseIsOrderedReliablyAndReachesNVST() throws {
        let bridge = NativeStreamInputBridge()
        let sink = RecordingNativeStreamInputSink()
        bridge.sink = sink
        bridge.configure(protocolVersion: 3, partiallyReliableGamepadMask: 0)
        let size = CGSize(width: 1280, height: 720)

        bridge.sendTouchMousePosition(CGPoint(x: 320, y: 180), streamSize: size, buttonDown: true)
        bridge.sendTouchMousePosition(CGPoint(x: 320, y: 180), streamSize: size, buttonDown: false)

        XCTAssertTrue(sink.partiallyReliablePackets.isEmpty)
        guard sink.reliablePackets.count == 4 else { return XCTFail("Expected position, press, position, release") }
        let outputs = try NativeStreamNVSTInput.translate(sink.reliablePackets[0], timestamp: 10, sequence: 3)
        guard case let .control(command)? = outputs.first else { return XCTFail("Missing native absolute input") }
        let expected = NvstRemoteInput.absoluteMouseMove(x: 320, y: 180, viewportWidth: 1280, viewportHeight: 720)
        XCTAssertEqual(command.payload,
            NvstRemoteInput.framed(expected, framing: .enveloped, sequence: 3, timestampMicroseconds: 10))
    }

    func testLaunchInputChoiceOverridesOnlyTheSessionInputProfile() {
        let game = Self.makeGame(title: "Touch-capable title", controls: ["TOUCHSCREEN"])
        let controllerVariant = GameLaunchOption(storefront: "Steam", appId: "123", supportedControls: ["GAMEPAD"])
        var settings = AppSettings.default
        settings.preferredColorQuality = StreamColorQuality.eightBit420.rawValue
        settings.touch.nativeTouchMode = .automatic

        XCTAssertEqual(NativeTouchSupport.launchInputModes(game: game, launchOption: nil, settings: settings,
                                                           physicalInputConnected: false),
                       [.nativeTouch, .controller])
        XCTAssertTrue(NativeTouchSupport.launchInputModes(game: game, launchOption: nil, settings: settings,
                                                          physicalInputConnected: true).isEmpty)
        XCTAssertTrue(NativeTouchSupport.launchInputModes(game: game, launchOption: controllerVariant,
                                                          settings: settings, physicalInputConnected: false).isEmpty)
        let touch = LaunchInputMode.nativeTouch.applying(to: settings)
        let controller = LaunchInputMode.controller.applying(to: settings)
        XCTAssertEqual(touch.touch.nativeTouchMode, .always)
        XCTAssertEqual(controller.touch.nativeTouchMode, .never)
        XCTAssertTrue(controller.streamerPreferences.touchControllerVisible)
        XCTAssertEqual(settings.touch.nativeTouchMode, .automatic)

        // An explicit Always or Never is the answer already.
        for mode in [NativeTouchMode.always, .never] {
            settings.touch.nativeTouchMode = mode
            XCTAssertTrue(NativeTouchSupport.launchInputModes(game: game, launchOption: nil, settings: settings,
                                                              physicalInputConnected: false).isEmpty)
        }
    }

    @MainActor
    func testFingerMouseRunsAlongsideTheOnScreenController() {
        var settings = LaunchInputMode.controller.applying(to: .default)
        settings.streamTutorialCompleted = true
        let coordinator = makeTouchControlsCoordinator(settings: settings)

        coordinator.setFingerMouseEnabled(true)
        XCTAssertTrue(coordinator.shouldShowVirtualController)
        XCTAssertTrue(coordinator.fingerMouseCaptureEnabled)
        coordinator.setFingerMouseEnabled(false)
        XCTAssertTrue(coordinator.shouldShowVirtualController)
        XCTAssertFalse(coordinator.fingerMouseCaptureEnabled)
    }

    func testLibraryOwnershipFollowsTheFreshLibraryForTheMatchingVariant() {
        func option(_ store: String, _ appId: String, _ status: String) -> GameLaunchOption {
            GameLaunchOption(storefront: store, appId: appId, supportedControls: [], libraryStatus: status)
        }
        let title = "Purchased game"
        let catalog = Self.makeGame(title: title, controls: [], options: [
            option("STEAM", "2", "NOT_OWNED"), option("STEAM", "3", "NOT_OWNED"), option("EPIC", "4", "MANUAL")])
        let fresh = Self.makeGame(title: title, controls: [], options: [option("STEAM", "2", "PLATFORM_SYNC")])

        let updated = LibrarySyncOwnership.applying(from: [fresh], to: [catalog])
        XCTAssertEqual(updated.first?.launchOptions,
                       [option("STEAM", "2", "PLATFORM_SYNC"), option("STEAM", "3", "NOT_OWNED"),
                        option("EPIC", "4", "MANUAL")])
        XCTAssertEqual(LibrarySyncOwnership.applying(from: [], to: [catalog]), [catalog])
    }

    func testCompletedSteamSyncRevokesOnlyMissingSteamPlatformOwnership() {
        func option(_ store: String, _ appId: String, _ status: String) -> GameLaunchOption {
            GameLaunchOption(storefront: store, appId: appId, supportedControls: [], libraryStatus: status)
        }
        let title = "Multiple storefronts"
        let catalog = Self.makeGame(title: title, controls: [], options: [
            option("STEAM", "2", "PLATFORM_SYNC"), option("STEAM", "3", "MANUAL"),
            option("EPIC", "4", "PLATFORM_SYNC"), option("STEAM", "5", "NOT_OWNED")])
        let purchased = option("STEAM", "5", "PLATFORM_SYNC")
        let synced = Self.makeGame(title: title, controls: [], options: [purchased])
        let expected = [option("STEAM", "2", "NOT_OWNED"), option("STEAM", "3", "MANUAL"),
                        option("EPIC", "4", "PLATFORM_SYNC"), purchased]

        let refreshed = LibrarySyncOwnership.afterSync(library: [synced], catalog: [catalog], syncedStore: "steam")
        XCTAssertEqual(refreshed.catalog.first?.launchOptions, expected)
        XCTAssertEqual(Set(refreshed.library.first?.launchOptions.map(\.id) ?? []), Set(expected.map(\.id)))
    }

    func testPendingSteamSyncAcceptsKnownPurchasesWithoutRevokingOwnership() {
        let owned = GameLaunchOption(storefront: "STEAM", appId: "2", supportedControls: [],
                                     libraryStatus: "PLATFORM_SYNC")
        let cached = Self.makeGame(title: "Existing game", controls: [], options: [owned])
        let new = GameLaunchOption(storefront: "STEAM", appId: "3", supportedControls: [],
                                   libraryStatus: "PLATFORM_SYNC")
        let newGame = Self.makeGame(title: "Newly cataloged game", controls: [], options: [new])

        let refreshed = LibrarySyncOwnership.afterSync(library: [newGame, newGame], catalog: [cached],
                                                       syncedStore: nil)
        XCTAssertEqual(refreshed.catalog.map(\.title), [cached.title, newGame.title])
        XCTAssertEqual(refreshed.catalog.first?.launchOptions, [owned])
    }

    private func deterministicProfile(
        for settings: AppSettings,
        membershipTier: String
    ) -> StreamVideoProfile {
        StreamSettingsResolver.profile(
            for: settings,
            nativeBounds: CGRect(x: 0, y: 0, width: 1_179, height: 2_556),
            nativeScale: 3,
            userInterfaceIdiom: .phone,
            membershipTier: membershipTier
        )
    }
}

private final class RecordingNativeStreamInputSink: NativeStreamInputSink {
    var reliablePackets: [Data] = []
    var partiallyReliablePackets: [Data] = []
    var logMessages: [String] = []

    func sendReliableInput(_ data: Data) {
        reliablePackets.append(data)
    }

    func sendPartiallyReliableInput(_ data: Data) {
        partiallyReliablePackets.append(data)
    }

    func logInputEvent(_ message: String) {
        logMessages.append(message)
    }
}

// MARK: - Redesign step 1a: theme, fonts and appearance migration

extension OpenNOWiOSParityTests {
    func testFontsAreRegistered() throws {
        let names = ["Nunito-SemiBold", "Nunito-Bold", "Nunito-ExtraBold", "Nunito-Black",
                     "IBMPlexMono-Medium", "IBMPlexMono-Bold"]
        XCTAssertEqual(OpenNOWFont.bundledFaces, names)
        for name in names {
            XCTAssertNotNil(UIFont(name: name, size: 16), "\(name) is not registered")
        }
        let black = try XCTUnwrap(UIFont(name: NunitoWeight.black.rawValue, size: 16))
        let traits = try XCTUnwrap(black.fontDescriptor.object(forKey: .traits) as? [UIFontDescriptor.TraitKey: Any])
        let weight = try XCTUnwrap(traits[.weight] as? CGFloat)
        XCTAssertGreaterThanOrEqual(weight, 0.5)
    }

    func testThemeTokensMatchDesktop() {
        func assertColor(_ color: OpenNOWThemeColor, _ hex: UInt32, alpha: Double = 1,
                         _ message: String, line: UInt = #line) {
            XCTAssertEqual(color.hex, hex, "\(message) hex", line: line)
            XCTAssertEqual(color.alpha, alpha, accuracy: 0.002, "\(message) alpha", line: line)
        }

        let theme = OpenNOWTheme()
        let dark = theme.tokens(for: .dark)
        let light = theme.tokens(for: .light)
        XCTAssertFalse(dark.isLight)
        XCTAssertTrue(light.isLight)

        // Theme.qml / DesktopTokens.qml, Nocturne.
        assertColor(dark.shell, 0x0B0F1A, "dark shell")
        assertColor(light.shell, 0xEEF3FA, "light shell")
        assertColor(dark.panel, 0x151B27, "dark panel")
        assertColor(light.panel, 0xF7F9FC, "light panel")
        assertColor(dark.face, 0xFFFFFF, "dark face")
        assertColor(light.face, 0x111827, "light face")
        assertColor(dark.faceText, 0x111827, "dark faceText")
        assertColor(light.faceText, 0xFFFFFF, "light faceText")
        assertColor(dark.seam, 0xFFFFFF, alpha: 0.14, "dark seam")
        assertColor(light.seam, 0x0A0F1A, alpha: 0.14, "light seam")
        assertColor(dark.textMuted, 0xFFFFFF, alpha: 0.64, "dark textMuted")
        assertColor(light.textMuted, 0x0A0F1A, alpha: 0.64, "light textMuted")
        assertColor(dark.raised, 0xFFFFFF, alpha: 0.078, "dark raised")
        assertColor(light.raisedStrong, 0x0A0F1A, alpha: 0.12, "light raisedStrong")
        assertColor(dark.glass, 0x0B0F1A, alpha: 0.72, "dark glass")
        assertColor(light.glassStrong, 0xEEF3FA, alpha: 0.94, "light glassStrong")
        assertColor(dark.focus, 0x7FD4FF, "dark focus")
        assertColor(light.focus, 0x12638C, "light focus")
        assertColor(dark.focusText, 0x111827, "dark focusText")
        assertColor(light.focusText, 0xFFFFFF, "light focusText")

        let translucent = OpenNOWTheme(translucent: true)
        assertColor(translucent.dark.glass, 0x0B0F1A, alpha: 0.52, "translucent glass")
        assertColor(translucent.dark.glassStrong, 0x0B0F1A, alpha: 0.74, "translucent glassStrong")

        let accents: [(ThemeAccent, UInt32, UInt32)] = [
            (.green, 0x6EE7B7, 0x126B4E), (.blue, 0x7FD4FF, 0x12638C), (.violet, 0xA78BFA, 0x7042BA),
            (.rose, 0xFF8A9A, 0xAA285B), (.coral, 0xFF8A80, 0xA9362C), (.amber, 0xFFD166, 0x806017),
            (.white, 0xFFFFFF, 0x374151)
        ]
        XCTAssertEqual(accents.map(\.0), ThemeAccent.allCases)
        for (accent, darkHex, lightHex) in accents {
            let overridden = OpenNOWTheme(accentOverride: accent)
            assertColor(overridden.dark.focus, darkHex, "\(accent) dark")
            assertColor(overridden.light.focus, lightHex, "\(accent) light")
            // contrastText: every dark accent takes dark ink, every light accent takes white.
            assertColor(overridden.dark.focusText, 0x111827, "\(accent) dark focusText")
            assertColor(overridden.light.focusText, 0xFFFFFF, "\(accent) light focusText")
        }

        // Settings drive the theme: no override means the pack accent.
        var settings = AppSettings.default
        settings.themeAccent = .coral
        XCTAssertEqual(OpenNOWTheme(settings: settings).dark.focus.hex, 0x7FD4FF)
        settings.themeAccentOverride = true
        XCTAssertEqual(OpenNOWTheme(settings: settings).dark.focus.hex, 0xFF8A80)
        settings.themePack = "unknown-pack"
        XCTAssertEqual(OpenNOWTheme(settings: settings).pack, .nocturne)
    }

    func testAccentMigrationMapsLegacyValues() throws {
        func decode(_ json: String) throws -> AppSettings {
            try JSONDecoder().decode(AppSettings.self, from: Data(json.utf8))
        }

        let openNow = try decode(#"{"uiAccent":"openNow"}"#)
        XCTAssertFalse(openNow.themeAccentOverride)
        XCTAssertEqual(openNow.accentChoice, .theme)

        let expected: [(String, ThemeAccent)] = [
            ("pixel", .blue), ("hotPink", .rose), ("lime", .green), ("coral", .coral),
            ("violet", .violet), ("classic", .green)
        ]
        for (legacy, accent) in expected {
            let settings = try decode(#"{"uiAccent":"\#(legacy)"}"#)
            XCTAssertTrue(settings.themeAccentOverride, legacy)
            XCTAssertEqual(settings.themeAccent, accent, legacy)
            XCTAssertEqual(settings.accentChoice, .accent(accent), legacy)
        }

        // Runs once: a stored new value wins over a leftover legacy key.
        let alreadyMigrated = try decode(#"{"uiAccent":"hotPink","themeAccentOverride":false,"themeAccent":"amber"}"#)
        XCTAssertFalse(alreadyMigrated.themeAccentOverride)
        XCTAssertEqual(alreadyMigrated.themeAccent, .amber)

        let fresh = try decode("{}")
        XCTAssertEqual(fresh.appTheme, .auto)
        XCTAssertEqual(fresh.themePack, "nocturne")
        XCTAssertEqual(fresh.themeAccent, .blue)
        XCTAssertFalse(fresh.themeAccentOverride)
        XCTAssertFalse(fresh.translucentUI)
    }

    func testBackgroundMigration() throws {
        func decode(_ json: String) throws -> AppSettings {
            try JSONDecoder().decode(AppSettings.self, from: Data(json.utf8))
        }

        let off = try decode(#"{"catalogWallpaperEnabled":false,"catalogWallpaperFilename":"a.jpg"}"#)
        XCTAssertEqual(off.background, .art)
        XCTAssertEqual(off.catalogWallpaperFilename, "a.jpg")

        let custom = try decode(#"{"catalogWallpaperEnabled":true,"catalogWallpaperFilename":"a.jpg","catalogWallpaperPreset":"absolute-cinema"}"#)
        XCTAssertEqual(custom.background, .custom)
        XCTAssertEqual(custom.catalogWallpaperFilename, "a.jpg")
        XCTAssertEqual(custom.backgroundImageOpacity, 0.30, accuracy: 0.0001)

        let cinema = try decode(#"{"catalogWallpaperEnabled":true,"catalogWallpaperPreset":"absolute-cinema"}"#)
        XCTAssertEqual(cinema.background, .solid)

        let abstract = try decode(#"{"catalogWallpaperEnabled":true,"catalogWallpaperPreset":"colorful-abstract"}"#)
        XCTAssertEqual(abstract.background, .gradient)

        let original = try decode(#"{"catalogWallpaperEnabled":true,"catalogWallpaperPreset":"original"}"#)
        XCTAssertEqual(original.background, .gradient)

        let alreadyMigrated = try decode(#"{"catalogWallpaperEnabled":true,"background":"solid"}"#)
        XCTAssertEqual(alreadyMigrated.background, .solid)
    }

    func testNewFieldsRoundTrip() throws {
        var settings = AppSettings.default
        settings.appTheme = .light
        settings.themePack = "nocturne"
        settings.accentChoice = .accent(.violet)
        settings.translucentUI = true
        settings.background = .custom
        settings.backgroundImageOpacity = 0.45
        settings.catalogWallpaperFilename = "custom.jpg"

        let data = try JSONEncoder().encode(settings)
        let restored = try JSONDecoder().decode(AppSettings.self, from: data)
        // Decoding normalises unrelated fields, so compare the appearance fields themselves.
        XCTAssertEqual(restored.appTheme, .light)
        XCTAssertEqual(restored.themePack, "nocturne")
        XCTAssertEqual(restored.accentChoice, .accent(.violet))
        XCTAssertTrue(restored.translucentUI)
        XCTAssertEqual(restored.background, .custom)
        XCTAssertEqual(restored.backgroundImageOpacity, 0.45, accuracy: 0.0001)
        XCTAssertEqual(restored.catalogWallpaperFilename, "custom.jpg")

        let object = try XCTUnwrap(JSONSerialization.jsonObject(with: data) as? [String: Any])
        for legacyKey in ["uiAccent", "expressiveUI", "liveSelectedOutlines", "catalogWallpaperEnabled", "catalogWallpaperPreset"] {
            XCTAssertNil(object[legacyKey], "\(legacyKey) is still encoded")
        }
        XCTAssertEqual(object["background"] as? String, "custom")
        XCTAssertEqual(object["appTheme"] as? String, "light")

        // Values from a newer build do not throw away the rest of the settings.
        let unknown = try JSONDecoder().decode(AppSettings.self, from: Data(
            #"{"appTheme":"sepia","themeAccent":"teal","background":"video","favoriteGameIds":["g"]}"#.utf8))
        XCTAssertEqual(unknown.appTheme, .auto)
        XCTAssertEqual(unknown.themeAccent, .blue)
        XCTAssertEqual(unknown.background, .art)
        XCTAssertEqual(unknown.favoriteGameIds, ["g"])

        settings.accentChoice = .theme
        XCTAssertFalse(settings.themeAccentOverride)
        XCTAssertEqual(settings.themeAccent, .violet, "choosing Theme keeps the last override for later")
    }
}

// MARK: - Redesign step 1b: component library

private struct ComponentFramesKey: PreferenceKey {
    static let defaultValue: [Int: CGRect] = [:]
    static func reduce(value: inout [Int: CGRect], nextValue: () -> [Int: CGRect]) {
        value.merge(nextValue()) { $1 }
    }
}

@MainActor
private final class ComponentFrameRecorder {
    var frames: [Int: CGRect] = [:]
}

extension OpenNOWiOSParityTests {
    @MainActor
    private func fittingSize<V: View>(_ view: V, width: CGFloat = 430,
                                      dynamicType: DynamicTypeSize = .large) -> CGSize {
        let host = UIHostingController(rootView: view.environment(\.dynamicTypeSize, dynamicType))
        return host.sizeThatFits(in: CGSize(width: width, height: 2_000))
    }

    @MainActor
    func testComponentHitTargets() {
        struct Probe {
            let name: String
            let view: AnyView
            var minWidth: CGFloat = 44
            var minHeight: CGFloat = 44
        }
        let probes: [Probe] = [
            Probe(name: "primary", view: AnyView(Button("Play") {}.buttonStyle(.openNowPrimary)), minHeight: 52),
            Probe(name: "primary with glyph", view: AnyView(Button {} label: {
                Label { Text("Play") } icon: { OpenNOWIcon(.play, size: 18) }
            }.buttonStyle(.openNowPrimary)), minHeight: 52),
            Probe(name: "secondary", view: AnyView(Button("OK") {}.buttonStyle(.openNowSecondary))),
            Probe(name: "danger", view: AnyView(Button("End") {}.buttonStyle(.openNowDanger))),
            Probe(name: "icon circle", view: AnyView(Button {} label: {
                Label("Pin", systemImage: "star")
            }.buttonStyle(.openNowIconCircle))),
            Probe(name: "chip", view: AnyView(OpenNOWChip("A", isSelected: false) {})),
            Probe(name: "chip with count", view: AnyView(OpenNOWChip("Steam", count: 3, store: "STEAM", isSelected: true) {})),
            Probe(name: "segment", view: AnyView(OpenNOWSegmented(
                selection: .constant(1), options: [OpenNOWOption(value: 1, label: "1")])), minWidth: 64 + 8, minHeight: 44 + 8),
            Probe(name: "search field", view: AnyView(OpenNOWSearchField(text: .constant(""), prompt: "Search")
                .frame(width: 200))),
            Probe(name: "search with filter", view: AnyView(OpenNOWSearchField(
                text: .constant("x"), prompt: "Search", isFilterActive: true, onFilter: {}).frame(width: 260))),
            Probe(name: "toggle", view: AnyView(Toggle("T", isOn: .constant(true)).labelsHidden().toggleStyle(.openNow)),
                  minWidth: 52),
            Probe(name: "slider", view: AnyView(OpenNOWSlider(value: .constant(0.5), accessibilityLabel: "S") {
                "\(Int($0 * 100))%"
            }.frame(width: 240))),
            Probe(name: "stepper", view: AnyView(OpenNOWStepper(selection: .constant("b"), options: ["a", "b", "c"].map {
                OpenNOWOption(value: $0, label: $0)
            }, accessibilityLabel: "Stepper")), minWidth: 190),
            Probe(name: "value pill", view: AnyView(OpenNOWValuePill(value: "A", accessibilityLabel: "Pill") {
                Button("A") {}
            })),
            Probe(name: "choice tile", view: AnyView(OpenNOWChoiceTile(title: "In-game", isSelected: true) {}),
                  minHeight: 56),
            Probe(name: "list row", view: AnyView(OpenNOWListRow(title: "Stream", systemImage: "display") {}),
                  minHeight: 64),
        ]
        for probe in probes {
            for size in [DynamicTypeSize.xSmall, .large, .accessibility3] {
                let fitted = fittingSize(probe.view.environment(\.openNowTheme, .standard), dynamicType: size)
                XCTAssertGreaterThanOrEqual(fitted.width, probe.minWidth, "\(probe.name) width at \(size)")
                XCTAssertGreaterThanOrEqual(fitted.height, probe.minHeight, "\(probe.name) height at \(size)")
            }
        }

        // A stepper is two 44 pt chevrons beside the value, so a 44 pt row holds three targets.
        let stepper = fittingSize(OpenNOWStepper(selection: .constant(1), options: [1, 2].map {
            OpenNOWOption(value: $0, label: "\($0)")
        }, accessibilityLabel: "S"))
        XCTAssertGreaterThanOrEqual(stepper.width, 44 * 3)

        // The icon square grows with Dynamic Type only up to 48 pt, so a list row keeps its text
        // width at accessibility sizes.
        for size in [DynamicTypeSize.xSmall, .large, .accessibility3, .accessibility5] {
            let square = fittingSize(OpenNOWIconSquare(systemImage: "display"), dynamicType: size)
            XCTAssertGreaterThanOrEqual(square.width, 40, "icon square at \(size)")
            XCTAssertLessThanOrEqual(square.width, 48, "icon square at \(size)")
            XCTAssertEqual(square.width, square.height, "icon square at \(size)")
        }
    }

    func testStepperSkipsLockedOptions() {
        let options = [
            OpenNOWOption(value: "720p", label: "720p"),
            OpenNOWOption(value: "1080p", label: "1080p"),
            OpenNOWOption(value: "1440p", label: "1440p", isEnabled: false),
            OpenNOWOption(value: "4K", label: "4K"),
            OpenNOWOption(value: "8K", label: "8K", isEnabled: false),
        ]
        typealias Stepper = OpenNOWStepper<String>
        XCTAssertEqual(Stepper.neighbour(of: "1080p", in: options, direction: 1)?.value, "4K")
        XCTAssertEqual(Stepper.neighbour(of: "4K", in: options, direction: -1)?.value, "1080p")
        XCTAssertNil(Stepper.neighbour(of: "4K", in: options, direction: 1), "8K is locked")
        XCTAssertNil(Stepper.neighbour(of: "720p", in: options, direction: -1))
        // A locked or unknown selection can still be stepped off in either direction.
        XCTAssertEqual(Stepper.neighbour(of: "1440p", in: options, direction: -1)?.value, "1080p")
        XCTAssertEqual(Stepper.neighbour(of: "1440p", in: options, direction: 1)?.value, "4K")
        XCTAssertEqual(Stepper.neighbour(of: "8K", in: options, direction: -1)?.value, "4K")
        XCTAssertEqual(Stepper.neighbour(of: "?", in: options, direction: 1)?.value, "720p")
        XCTAssertEqual(Stepper.neighbour(of: "?", in: options, direction: -1)?.value, "4K")
    }

    func testWrapLayoutRowPitch() {
        let layout = OpenNOWWrapLayout()
        // Nine 100 pt chips in 330 pt: three a row, three rows, 40 pt visuals on a 44 pt pitch.
        let result = layout.arrange(idealWidths: Array(repeating: 100, count: 9), width: 330) { _, _ in 40 }
        let rowMids = Array(Set(result.frames.map(\.midY))).sorted()
        XCTAssertEqual(rowMids.count, 3)
        XCTAssertEqual(rowMids[1] - rowMids[0], 44, accuracy: 0.001)
        XCTAssertEqual(rowMids[2] - rowMids[1], 44, accuracy: 0.001)
        XCTAssertEqual(result.size.height, 132, accuracy: 0.001)
        XCTAssertEqual(result.frames[1].minX - result.frames[0].maxX, 8, accuracy: 0.001)
        XCTAssertTrue(result.frames.allSatisfy { $0.maxX <= 330 })

        // A taller child (large text) makes only its own row taller.
        let tall = layout.arrange(idealWidths: [100, 100, 100, 100], width: 210) { index, _ in index == 2 ? 60 : 44 }
        XCTAssertEqual(tall.size.height, 44 + 60)
        // Nothing overflows a narrow container.
        let narrow = layout.arrange(idealWidths: [500], width: 120) { _, _ in 44 }
        XCTAssertEqual(narrow.frames[0].width, 120)
    }

    @MainActor
    func testWrapLayoutRowPitchForRealChips() async throws {
        let recorder = ComponentFrameRecorder()
        let titles = ["All", "Favorites", "Steam", "Epic", "Ubisoft", "Xbox", "GOG", "Battle.net", "EA"]
        let view = OpenNOWWrapLayout {
            ForEach(Array(titles.enumerated()), id: \.offset) { index, title in
                OpenNOWChip(title, count: index, isSelected: index == 0) {}
                    .background(GeometryReader { proxy in
                        Color.clear.preference(key: ComponentFramesKey.self, value: [index: proxy.frame(in: .named("wrap"))])
                    })
            }
        }
        .coordinateSpace(name: "wrap")
        .frame(width: 240)
        .onPreferenceChange(ComponentFramesKey.self) { recorder.frames = $0 }

        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(x: 0, y: 0, width: 320, height: 600)
        window.rootViewController = UIHostingController(rootView: view)
        window.isHidden = false
        defer { window.isHidden = true; window.rootViewController = nil }
        window.layoutIfNeeded()
        try await Task.sleep(nanoseconds: 300_000_000)

        XCTAssertEqual(recorder.frames.count, titles.count)
        let rowMids = Array(Set(recorder.frames.values.map { ($0.midY * 2).rounded() / 2 })).sorted()
        XCTAssertGreaterThanOrEqual(rowMids.count, 3, "chips should wrap onto at least three rows")
        for (upper, lower) in zip(rowMids, rowMids.dropFirst()) {
            XCTAssertEqual(lower - upper, 44, accuracy: 0.5)
        }
        for frame in recorder.frames.values {
            XCTAssertGreaterThanOrEqual(frame.height, 44)
            XCTAssertGreaterThanOrEqual(frame.width, 44)
        }
    }

    @MainActor
    func testSegmentedWrapsAtNarrowWidth() {
        // Eight 64 pt options at 200 pt balance into three rows of at most three equal columns.
        let layout = OpenNOWWrapLayout(spacing: 4, uniformColumns: true)
        let wrapped = layout.arrange(idealWidths: Array(repeating: 64, count: 8), width: 200) { _, _ in 44 }
        XCTAssertEqual(Set(wrapped.frames.map(\.minY)).count, 3)
        XCTAssertEqual(wrapped.frames[0].width, (200 - 8) / 3, accuracy: 0.001)
        XCTAssertEqual(wrapped.size.height, 132)
        // When everything fits, one row shares the full width.
        let single = layout.arrange(idealWidths: [64, 64, 64, 64], width: 400) { _, _ in 44 }
        XCTAssertEqual(Set(single.frames.map(\.minY)).count, 1)
        XCTAssertEqual(single.frames[3].maxX, 400, accuracy: 0.001)

        let options = [30, 60, 90, 120, 144, 165, 240, 360].map { OpenNOWOption(value: $0, label: "\($0)") }
        let segmented = OpenNOWSegmented(selection: .constant(60), options: options)
        let wide = fittingSize(segmented, width: 800)
        let narrow = fittingSize(segmented, width: 220)
        XCTAssertEqual(wide.height, 44 + 8, accuracy: 0.5, "one row of 44 pt hits plus the 4 pt track padding")
        XCTAssertGreaterThanOrEqual(narrow.height, 44 * 2 + 8, "narrow widths wrap onto more rows")
        XCTAssertLessThanOrEqual(narrow.width, 220)
    }

    func testStoreMarksAndLucideGlyphsResolve() {
        for store in ["STEAM", "Epic Games Store", "EGS", "XBOX_GAME_PASS", "UBISOFT_CONNECT", "GOG", "BATTLE_NET", "EA_APP", "GAIJIN", "NVIDIA"] {
            let asset = OpenNOWStoreMark.assetName(for: store)
            XCTAssertNotNil(asset, store)
            XCTAssertNotNil(asset.flatMap { UIImage(named: $0) }, "\(store) mark is missing from the asset catalog")
        }
        XCTAssertNil(OpenNOWStoreMark.assetName(for: "SOMETHING_ELSE"))
        for glyph in OpenNOWGlyph.allCases {
            XCTAssertNotNil(UIImage(named: glyph.rawValue), "\(glyph) is missing from the asset catalog")
        }
        XCTAssertNotNil(UIImage(named: "WallpaperDefault"))
        XCTAssertNotNil(Bundle.main.url(forResource: "Lucide-LICENSE", withExtension: "txt"))
    }
    @MainActor
    func testNavPillFitsCompactWidth() {
        func pill(_ tab: OpenNOWTab, _ variant: OpenNOWNavPill.Variant) -> some View {
            OpenNOWNavPill(selection: tab, variant: variant, onSelect: { _ in }, onSearch: {})
                .environment(\.openNowTheme, .standard)
                .environment(\.verticalSizeClass, .regular)
        }
        // 6 pt padding each side, four tabs and Search at 44 pt, five 2 pt gaps, a 1 pt seam
        // with 2 pt margins: every item is exactly 44 pt wide.
        let iconOnlyWidth: CGFloat = 12 + 5 * 44 + 5 * 2 + 5
        for width: CGFloat in [320, 375, 393] {
            let available = width - 24
            for size in [DynamicTypeSize.large, .xLarge, .xxLarge, .xxxLarge, .accessibility3] {
                for tab in OpenNOWTab.allCases {
                    let labelled = fittingSize(pill(tab, .labelled), width: 1_000, dynamicType: size)
                    let iconOnly = fittingSize(pill(tab, .iconOnly), width: 1_000, dynamicType: size)
                    let fitted = fittingSize(pill(tab, .automatic), width: available, dynamicType: size)
                    let context = "\(tab) at \(size) on \(width) pt"
                    XCTAssertLessThanOrEqual(fitted.width, available, context)
                    XCTAssertEqual(iconOnly.width, iconOnlyWidth, accuracy: 0.5, context)
                    XCTAssertEqual(iconOnly.height, 56, accuracy: 0.5, context)
                    XCTAssertEqual(fitted.height, 56, accuracy: 0.5, context)
                    XCTAssertGreaterThan(labelled.width, iconOnly.width, context)
                    let showsLabel = OpenNOWNavPill.allowsLabels(at: size) && labelled.width <= available
                    XCTAssertEqual(fitted.width, showsLabel ? labelled.width : iconOnly.width, accuracy: 0.5, context)
                }
            }
        }
        XCTAssertTrue(OpenNOWNavPill.allowsLabels(at: .xLarge))
        XCTAssertFalse(OpenNOWNavPill.allowsLabels(at: .xxLarge))
        // At the default size the labelled pill is about 319 pt with Settings selected, so a
        // 375 pt phone shows the label.
        let settings = fittingSize(pill(.settings, .automatic), width: 375 - 24)
        XCTAssertEqual(settings.width, 319, accuracy: 12)
        XCTAssertGreaterThan(settings.width, iconOnlyWidth)
        // Landscape: a 52 pt bar with 4 pt padding around the same 44 pt items.
        let landscape = fittingSize(OpenNOWNavPill(selection: .home, variant: .iconOnly, onSelect: { _ in }, onSearch: {})
            .environment(\.verticalSizeClass, .compact), width: 1_000)
        XCTAssertEqual(landscape.height, 52, accuracy: 0.5)
        XCTAssertEqual(landscape.width, iconOnlyWidth - 4, accuracy: 0.5)
    }

    func testShellChoiceUsesBothSizeClasses() {
        XCTAssertEqual(OpenNOWShellLayout(horizontal: .regular, vertical: .regular), .split)
        XCTAssertEqual(OpenNOWShellLayout(horizontal: .regular, vertical: .compact), .pill, "Pro Max landscape")
        XCTAssertEqual(OpenNOWShellLayout(horizontal: .compact, vertical: .regular), .pill, "phone portrait, Slide Over")
        XCTAssertEqual(OpenNOWShellLayout(horizontal: .compact, vertical: .compact), .pill, "phone landscape")
        XCTAssertEqual(OpenNOWShellLayout(horizontal: nil, vertical: .regular), .pill)
        XCTAssertEqual(OpenNOWTab.allCases.map(\.title), ["Home", "Library", "Store", "Settings"])
        // `--opennow-settings-route=sessionHistory` and deep links name the route by raw value.
        XCTAssertEqual(SettingsRouteTarget(rawValue: "sessionHistory"), .sessionHistory)
    }

    func testSessionStatusSummaryLabels() throws {
        func summary(_ status: Int?, queue: Int? = nil, availability: SessionAvailability = .available,
                     remote: Bool = false, embedded: Bool = true) throws -> SessionStatusSummary {
            try XCTUnwrap(SessionStatusSummary(title: "Game", activeStatus: status, queuePosition: queue,
                                               availability: availability, hasRemoteCandidate: remote,
                                               supportsEmbeddedStreamer: embedded))
        }
        XCTAssertNil(SessionStatusSummary(title: "Game", activeStatus: nil, queuePosition: nil, availability: .available,
                                          hasRemoteCandidate: false, supportsEmbeddedStreamer: true))
        let cases: [(SessionStatusSummary, SessionStatusSummary.Tone, String, String, String)] = [
            (try summary(1, queue: 12), .waiting, "Queue #12", "Queue #12", "queue position 12"),
            (try summary(1, queue: 1), .waiting, "Next", "Next in queue", "next in queue"),
            (try summary(1), .waiting, "Queued", "Queued", "session queued"),
            (try summary(2), .ready, "Ready", "Ready to connect", "session ready"),
            (try summary(3), .ready, "Ready", "Ready to return", "session ready"),
            (try summary(3, embedded: false), .ready, "Ready", "Ready on another platform", "session ready"),
            (try summary(1, queue: 4, availability: .checking), .checking, "Checking", "Checking cloud session…", "checking session"),
            (try summary(3, availability: .unverified), .unknown, "Check", "Status unavailable · Tap to check",
             "session status unavailable"),
            (try summary(nil, remote: true), .unknown, "Check", "Check cloud session", "session status unavailable"),
        ]
        for (value, tone, short, long, home) in cases {
            XCTAssertEqual(value.tone, tone, long)
            XCTAssertEqual(value.shortLabel, short, long)
            XCTAssertEqual(value.longSubtitle, long)
            XCTAssertEqual(value.homeAccessibilityValue, home, long)
        }
    }
}

// MARK: - Redesign step 1d: Home, posters, shelves, controller remap

extension OpenNOWiOSParityTests {
    /// Every accessibility element under `root`, as UIKit would hand them to VoiceOver.
    @MainActor
    private func accessibilityElements(in root: NSObject) -> [NSObject] {
        var found: [NSObject] = []
        var seen = Set<ObjectIdentifier>()
        func visit(_ object: NSObject) {
            guard seen.insert(ObjectIdentifier(object)).inserted else { return }
            if object.isAccessibilityElement { found.append(object) }
            if let elements = object.accessibilityElements as? [NSObject] {
                elements.forEach(visit)
            } else {
                let count = object.accessibilityElementCount()
                if count != NSNotFound, count > 0 {
                    for index in 0..<count {
                        if let element = object.accessibilityElement(at: index) as? NSObject { visit(element) }
                    }
                }
            }
            if let view = object as? UIView { view.subviews.forEach(visit) }
        }
        visit(root)
        return found
    }

    @MainActor
    private func hostInWindow<V: View>(_ view: V, size: CGSize = CGSize(width: 393, height: 852)) throws
        -> (UIWindow, UIHostingController<V>) {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let window = UIWindow(windowScene: scene)
        window.frame = CGRect(origin: .zero, size: size)
        let host = UIHostingController(rootView: view)
        window.rootViewController = host
        window.isHidden = false
        window.layoutIfNeeded()
        return (window, host)
    }

    @MainActor
    func testPosterCardHasNoInlinePlayButton() async throws {
        let game = OpenNOWStore.debugStorePreviewGames[0]
        var played = 0
        let card = OpenNOWPosterCard(game: game, isPinned: true, showsPinnedBadge: true, canPlay: true,
                                     onOpen: {}, onPlay: { played += 1 }, onTogglePin: {}, onChooseLauncher: {})
            .frame(width: 112)
            .openNowTheme(AppSettings.default)
        let (window, host) = try hostInWindow(card)
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 300_000_000)

        let elements = accessibilityElements(in: host.view)
        let labels = elements.compactMap(\.accessibilityLabel)
        XCTAssertTrue(labels.contains { $0.hasPrefix(game.title) }, "the poster must be readable: \(labels)")
        let buttons = elements.filter { $0.accessibilityTraits.contains(.button) }
        XCTAssertEqual(buttons.count, 1, "only the poster itself is a button: \(labels)")
        XCTAssertFalse(labels.contains { $0.localizedCaseInsensitiveContains("play") || $0.localizedCaseInsensitiveContains("launch") },
                       "no inline play button: \(labels)")
        let poster = try XCTUnwrap(buttons.first)
        XCTAssertEqual(poster.accessibilityLabel, "\(game.title), Steam, owned, \(storeDisplayName("EPIC")), pinned")
        // Play is still reachable, from the long-press menu and as a VoiceOver action.
        let actions = (poster.accessibilityCustomActions ?? []).map(\.name)
        XCTAssertEqual(Set(actions), ["Play", "Remove from Home", "Choose Launcher"])
        XCTAssertEqual(played, 0)
    }

    func testPosterLaunchersAreUniqueWithOwnership() {
        let steamA = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil, libraryStatus: "NOT_OWNED")
        let steamB = GameLaunchOption(storefront: "Steam", appId: "2", supportedControls: nil, libraryStatus: "IN_LIBRARY")
        let epic = GameLaunchOption(storefront: "EPIC", appId: "3", supportedControls: nil)
        let unknown = GameLaunchOption(storefront: "MYSTERY", appId: "4", supportedControls: nil)
        let game = CloudGame(id: "g", title: "Game", genre: "", platform: "", icon: "", imageUrl: nil,
            launchAppId: nil, launchOptions: [steamA, epic, steamB, unknown], uuid: nil, summary: nil,
            longDescription: nil, publisher: nil, developer: nil, releaseDate: nil, featureLabels: nil, tags: nil,
            stores: nil, playType: nil, membershipTierLabel: nil, catalogSectionId: nil, catalogSectionTitle: nil,
            contentRatings: nil)
        XCTAssertEqual(OpenNOWPosterLauncher.launchers(for: game), [
            OpenNOWPosterLauncher(store: "STEAM", owned: true),
            OpenNOWPosterLauncher(store: "EPIC", owned: false),
        ])
    }

    @MainActor
    func testHomeOmitsCatalogGrid() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        func home() -> some View {
            HomeView().environmentObject(store)
                .environmentObject(CatalogControllerShortcutCoordinator())
                .openNowTheme(store.settings)
        }
        let (window, host) = try hostInWindow(home())
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 600_000_000)
        host.view.layoutIfNeeded()

        func descendants(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(descendants) }
        func controllers(_ controller: UIViewController) -> [UIViewController] {
            [controller] + controller.children.flatMap(controllers)
        }
        func labels() -> [String] { accessibilityElements(in: host.view).compactMap(\.accessibilityLabel) }

        let shown = labels()
        for heading in ["New on GeForce NOW", "Jump back in", "Favourites", "Your library"] {
            XCTAssertTrue(shown.contains { $0.hasPrefix(heading) }, "\(heading) missing from \(shown)")
        }
        for gridText in ["Recommendations", "Results", "Sort", "Filter"] {
            XCTAssertFalse(shown.contains { $0.hasPrefix(gridText) }, "\(gridText) belongs to the Store grid: \(shown)")
        }
        // Pull to refresh still reloads the catalog.
        XCTAssertTrue(descendants(host.view).contains { ($0 as? UIScrollView)?.refreshControl != nil },
                      "Home keeps pull to refresh")
        // No search of its own: Home's Search goes to Library.
        XCTAssertTrue(descendants(host.view).compactMap { $0 as? UISearchBar }.isEmpty)
        XCTAssertTrue(controllers(host).allSatisfy { $0.navigationItem.searchController == nil })
        // No catalog grid: the six preview games appear once each across the shelves, where a
        // grid under them would repeat the catalog.
        let titles = Set(store.allGames.map(\.title))
        let posters = accessibilityElements(in: host.view).filter {
            $0.accessibilityHint == "Opens game details"
                && titles.contains(String(($0.accessibilityLabel ?? "").prefix { $0 != "," }))
        }
        XCTAssertGreaterThanOrEqual(posters.count, 3)
        XCTAssertLessThanOrEqual(posters.count, store.allGames.count)
        XCTAssertNil(shown.first { $0.hasPrefix("Session,") }, "no strip without a session")

        store.installDebugActiveSessionPreview(ready: true)
        try await Task.sleep(nanoseconds: 400_000_000)
        host.view.layoutIfNeeded()
        XCTAssertNotNil(labels().first { $0.hasPrefix("Session, ") }, "the strip shows while a session exists")
    }

    @MainActor
    func testControllerShortcutMapping() {
        let coordinator = CatalogControllerShortcutCoordinator()
        let owner = UUID()
        var pins = 0
        coordinator.updateFocusedActions(owner: owner, isFocused: true, togglePin: { pins += 1 })
        coordinator.handle(.y)
        XCTAssertEqual(pins, 1, "Y pins to Home or removes from Home")
        coordinator.handle(.x)
        coordinator.handle(.a)
        XCTAssertEqual(pins, 1, "X is unbound and A belongs to the focus engine; nothing plays")
        coordinator.clearFocusedActions(owner: owner)
        coordinator.handle(.y)
        XCTAssertEqual(pins, 1, "no focused card, no action")
    }

    func testCardTitlesDefaultOnForNewInstallsOnly() throws {
        XCTAssertTrue(AppSettings.default.showCardTitles)
        let fresh = try JSONDecoder().decode(AppSettings.self, from: Data(#"{"favoriteGameIds":[]}"#.utf8))
        XCTAssertTrue(fresh.showCardTitles)
        let stored = try JSONDecoder().decode(AppSettings.self, from: Data(#"{"showCardTitles":false}"#.utf8))
        XCTAssertFalse(stored.showCardTitles, "a stored choice is kept")
        XCTAssertFalse(fresh.showFavoriteIconOnGameCards, "the pinned badge stays off by default")
    }
}

// MARK: - Redesign step 1e: Library and the shared filter sheet

extension OpenNOWiOSParityTests {
    @MainActor
    func testLibraryChipCountsMatchTheirFilteredItems() throws {
        let games = OpenNOWStore.debugStorePreviewGames
        let index = try LibraryCatalogIndex(games: games)
        let favorites: Set<String> = [games[3].id, games[0].id]
        var narrowed = LibraryScreenCriteria()
        narrowed.genre = "Action"
        var searched = LibraryScreenCriteria()
        searched.query = "night"
        var favouritesFirst = LibraryScreenCriteria()
        favouritesFirst.favoritesOnly = true
        for criteria in [LibraryScreenCriteria(), narrowed, searched, favouritesFirst] {
            let counts = try index.collectionCounts(matching: criteria, favoriteIDs: favorites)
            let collections = [LibraryCollection.all, .favourites] + index.stores.map(LibraryCollection.store)
            for collection in collections {
                let shown = try index.items(matching: criteria.showing(collection), favoriteIDs: favorites)
                XCTAssertEqual(counts.count(for: collection), shown.count, "\(collection) with \(criteria)")
                XCTAssertTrue(criteria.showing(collection).isShowing(collection))
            }
        }
        // Chips are one choice; search and the sheet's filters survive a chip change.
        var criteria = narrowed
        criteria.query = "a"
        let epic = criteria.showing(.store("EPIC"))
        XCTAssertEqual(epic.storefront, "EPIC")
        XCTAssertFalse(epic.favoritesOnly)
        XCTAssertEqual(epic.genre, "Action")
        XCTAssertEqual(epic.query, "a")
        XCTAssertFalse(epic.isShowing(.all))
        XCTAssertNil(epic.showing(.favourites).storefront)
    }

    @MainActor
    func testLibrarySubtitleMatchesDisplayedCount() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        let titles = Set(store.allGames.map(\.title))

        func library(_ criteria: LibraryScreenCriteria = LibraryScreenCriteria()) -> some View {
            LibraryView(initialCriteria: criteria).environmentObject(store)
                .environmentObject(CatalogControllerShortcutCoordinator())
                .openNowTheme(store.settings)
        }

        struct Shown {
            var subtitle: (shown: Int, total: Int?)?
            var posters = 0
            var chips: [String: Int] = [:]
            var chipElements: [String: NSObject] = [:]
        }

        func read(_ host: UIViewController) -> Shown {
            var shown = Shown()
            for element in accessibilityElements(in: host.view) {
                let label = element.accessibilityLabel ?? ""
                if label.hasPrefix("Library, "), element.accessibilityTraits.contains(.header) {
                    let numbers = label.split(whereSeparator: { !$0.isNumber }).compactMap { Int($0) }
                    shown.subtitle = numbers.first.map { ($0, numbers.count > 1 ? numbers[1] : nil) }
                } else if element.accessibilityHint == "Opens game details",
                          titles.contains(String(label.prefix { $0 != "," })) {
                    shown.posters += 1
                } else if element.accessibilityTraits.contains(.button),
                          let comma = label.range(of: ", ", options: .backwards),
                          let count = Int(label[comma.upperBound...]) {
                    let title = String(label[..<comma.lowerBound])
                    shown.chips[title] = count
                    shown.chipElements[title] = element
                }
            }
            return shown
        }

        func settle(_ host: UIViewController) async throws {
            try await Task.sleep(nanoseconds: 700_000_000)
            host.view.layoutIfNeeded()
        }

        let (window, host) = try hostInWindow(library(), size: CGSize(width: 393, height: 1400))
        defer { window.isHidden = true; window.rootViewController = nil }
        try await settle(host)

        let all = read(host)
        let steam = storeDisplayName("STEAM"), epic = storeDisplayName("EPIC")
        XCTAssertEqual(Set(all.chips.keys), ["All", "Favourites", steam, epic], "chips: \(all.chips)")
        XCTAssertEqual(all.subtitle?.shown, all.posters, "All: the subtitle counts what the grid shows")
        XCTAssertNil(all.subtitle?.total, "nothing is narrowed, so there is no \"of\"")
        XCTAssertEqual(all.chips["All"], all.posters)

        // Each chip, chosen: the header and its own count both equal the posters shown.
        for chip in ["Favourites", epic, steam, "All"] {
            let element = try XCTUnwrap(read(host).chipElements[chip], "no \(chip) chip")
            let expected = try XCTUnwrap(all.chips[chip])
            XCTAssertTrue(element.accessibilityActivate(), "\(chip) chip did not activate")
            try await settle(host)
            let shown = read(host)
            XCTAssertEqual(shown.posters, expected, "\(chip): the chip's count is what the grid shows")
            XCTAssertEqual(shown.subtitle?.shown, shown.posters, "\(chip): the subtitle counts the grid")
            XCTAssertEqual(shown.subtitle?.total, chip == "All" ? nil : all.posters, "\(chip): \(String(describing: shown.subtitle))")
            XCTAssertTrue(element.accessibilityTraits.contains(.selected) || read(host).chipElements[chip]?
                .accessibilityTraits.contains(.selected) == true, "\(chip) shows as selected")
        }

        // A search narrows the grid, the subtitle and every chip's count together.
        var query = LibraryScreenCriteria()
        query.query = "Night"
        let (searchWindow, searchHost) = try hostInWindow(library(query), size: CGSize(width: 393, height: 1400))
        defer { searchWindow.isHidden = true; searchWindow.rootViewController = nil }
        try await settle(searchHost)
        let searched = read(searchHost)
        XCTAssertEqual(searched.posters, 1)
        XCTAssertEqual(searched.subtitle?.shown, searched.posters)
        XCTAssertEqual(searched.subtitle?.total, all.posters)
        XCTAssertEqual(searched.chips["All"], searched.posters)
        XCTAssertEqual(searched.chips["Favourites"], 1, "Night Drive is the pinned preview game")
    }

    /// The header draws the count, not only its accessibility label, while the session chip and
    /// the profile chip share the bar: phone widths, the widest chip label and the header's
    /// Dynamic Type cap, each with the library whole and narrowed.
    @MainActor
    func testLibraryHeaderDrawsTheCountBesideTheSessionChip() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        store.installDebugActiveSessionPreview(ready: false)
        let identifierPrefix = "OpenNOWPageHeader.subtitle="
        func numbers(_ text: String) -> [Int] { text.split(whereSeparator: { !$0.isNumber }).compactMap { Int($0) } }

        var epic = LibraryScreenCriteria()
        epic.storefront = "EPIC"
        var action = LibraryScreenCriteria()
        action.genre = "Action"
        var searched = LibraryScreenCriteria()
        searched.query = "Ni"
        var favourites = LibraryScreenCriteria()
        favourites.favoritesOnly = true
        favourites.query = "no such game"
        let cases: [(String, LibraryScreenCriteria)] = [("all", LibraryScreenCriteria()), ("Epic", epic),
                                                        ("Action", action), ("search", searched),
                                                        ("empty Favourites", favourites)]

        for size in [DynamicTypeSize.large, .xxxLarge] {
            for width in [375.0, 393.0, 402.0] {
                for (name, criteria) in cases {
                    let view = LibraryView(initialCriteria: criteria).environmentObject(store)
                        .environmentObject(CatalogControllerShortcutCoordinator())
                        .environment(\.dynamicTypeSize, size)
                        .openNowTheme(store.settings)
                    let (window, host) = try hostInWindow(view, size: CGSize(width: width, height: 900))
                    defer { window.isHidden = true; window.rootViewController = nil }
                    try await Task.sleep(nanoseconds: 700_000_000)
                    host.view.layoutIfNeeded()

                    let context = "\(name) at \(Int(width)) pt, \(size)"
                    let elements = accessibilityElements(in: host.view)
                    XCTAssertTrue(elements.contains { $0.accessibilityLabel?.hasPrefix("Session, ") == true },
                                  "\(context): the session chip is in the header")
                    let header = try XCTUnwrap(elements.first {
                        $0.accessibilityTraits.contains(.header) && $0.accessibilityLabel?.hasPrefix("Library, ") == true
                    }, context)
                    // SwiftUI's accessibility nodes answer the identifier through key-value coding.
                    let identifier = header.value(forKey: "accessibilityIdentifier") as? String ?? ""
                    XCTAssertTrue(identifier.hasPrefix(identifierPrefix), "\(context): \(identifier)")
                    let drawn = String(identifier.dropFirst(identifierPrefix.count))
                    let announced = numbers(header.accessibilityLabel ?? "")
                    XCTAssertFalse(drawn.isEmpty, "\(context): the header draws no count (says \(header.accessibilityLabel ?? ""))")
                    XCTAssertEqual(numbers(drawn), announced, "\(context): drawn \"\(drawn)\"")
                    XCTAssertEqual(announced.count, name == "all" ? 1 : 2, "\(context): \(header.accessibilityLabel ?? "")")
                    XCTAssertLessThanOrEqual(header.accessibilityFrame.maxX, width, context)
                }
            }
        }
    }

    @MainActor
    func testLibraryHasOneFilterEntryPointAndListsAtAccessibilitySizes() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        func library(_ size: DynamicTypeSize) -> some View {
            LibraryView().environmentObject(store)
                .environmentObject(CatalogControllerShortcutCoordinator())
                .environment(\.dynamicTypeSize, size)
                .openNowTheme(store.settings)
        }
        func descendants(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(descendants) }

        let (window, host) = try hostInWindow(library(.large), size: CGSize(width: 393, height: 1400))
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 700_000_000)
        host.view.layoutIfNeeded()
        let elements = accessibilityElements(in: host.view)
        let labels = elements.compactMap(\.accessibilityLabel)
        XCTAssertEqual(labels.filter { $0 == "Filters" }.count, 1, "one filter entry point: \(labels)")
        for retired in ["Filter Library", "Library Sort and View", "Library collection", "Filter by launcher", "All Launchers"] {
            XCTAssertFalse(labels.contains(retired), "\(retired) is replaced by the filter sheet and chips")
        }
        XCTAssertTrue(descendants(host.view).compactMap { $0 as? UISegmentedControl }.isEmpty,
                      "no segmented All / Favorites control")
        XCTAssertTrue(descendants(host.view).compactMap { $0 as? UISearchBar }.isEmpty, "search is the inline field")
        XCTAssertTrue(labels.contains("Search your library"))

        // Grid rows hold three posters side by side; the list puts one game per row.
        func posterFrames(_ host: UIViewController) -> [CGRect] {
            accessibilityElements(in: host.view)
                .filter { $0.accessibilityHint == "Opens game details" }
                .map(\.accessibilityFrame)
        }
        let gridFrames = posterFrames(host)
        XCTAssertEqual(Set(gridFrames.map { $0.minY.rounded() }).count, 2, "six posters in two rows of three")

        let (largeWindow, largeHost) = try hostInWindow(library(.accessibility3), size: CGSize(width: 393, height: 3000))
        defer { largeWindow.isHidden = true; largeWindow.rootViewController = nil }
        try await Task.sleep(nanoseconds: 700_000_000)
        largeHost.view.layoutIfNeeded()
        let listFrames = posterFrames(largeHost)
        XCTAssertFalse(listFrames.isEmpty)
        XCTAssertEqual(Set(listFrames.map { $0.minY.rounded() }).count, listFrames.count, "the list has one game per row")
    }

    @MainActor
    func testCatalogFilterSheetResetAndLayoutLock() async throws {
        var values = CatalogFilterValues(sort: LibraryOrder.title, store: "STEAM", genre: "Action")
        var layout = CatalogLayout.grid
        let options = CatalogFilterOptions(
            sorts: LibraryOrder.allCases.map { OpenNOWOption(value: $0, label: $0.title) },
            defaultSort: .recent,
            stores: [CatalogFilterChoice(id: "STEAM", title: "Steam", store: "STEAM", count: 6)],
            genres: [CatalogFilterChoice(id: "Action", title: "Action")],
            offersTouchFilter: true)
        let sheet = CatalogFilterSheet(values: Binding(get: { values }, set: { values = $0 }), options: options,
                                       layout: Binding(get: { layout }, set: { layout = $0 }))
            .openNowTheme(AppSettings.default)
        let (window, host) = try hostInWindow(sheet)
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 400_000_000)
        host.view.layoutIfNeeded()

        let elements = accessibilityElements(in: host.view)
        let labels = elements.compactMap(\.accessibilityLabel)
        for expected in ["Filter & sort", "Recently Played", "Title", "All stores", "Steam, 6", "All genres", "Action",
                         "Touch controls", "Grid", "List", "Reset filters", "Done"] {
            XCTAssertTrue(labels.contains(expected), "\(expected) missing from \(labels)")
        }
        for element in elements where element.accessibilityTraits.contains(.button) {
            XCTAssertGreaterThanOrEqual(element.accessibilityFrame.height, 44 - 0.5, element.accessibilityLabel ?? "")
        }
        let reset = try XCTUnwrap(elements.first { $0.accessibilityLabel == "Reset filters" })
        XCTAssertTrue(reset.accessibilityActivate())
        XCTAssertEqual(values, CatalogFilterValues(sort: .recent))
        let list = try XCTUnwrap(elements.first { $0.accessibilityLabel == "List" })
        XCTAssertTrue(list.accessibilityActivate())
        XCTAssertEqual(layout, .list)
    }
}

// MARK: - Redesign step 1f: Store

extension OpenNOWiOSParityTests {
    @MainActor
    private func storePage(_ store: OpenNOWStore, criteria: StoreScreenCriteria = StoreScreenCriteria(),
                           size: DynamicTypeSize = .large) -> some View {
        BrowseView(initialCriteria: criteria).environmentObject(store)
            .environmentObject(CatalogControllerShortcutCoordinator())
            .environment(\.dynamicTypeSize, size)
            .openNowTheme(store.settings)
    }

    @MainActor
    func testStoreSelectionFiltersCountsAndSorts() {
        let games = OpenNOWStore.debugStorePreviewGames
        let favorites: Set<String> = [games[3].id]
        let all = StoreCatalogSelection(games: games, criteria: StoreScreenCriteria(), favoriteIDs: favorites)
        XCTAssertEqual(all.games.map(\.title), games.map(\.title).sorted(), "Title is the default order")
        XCTAssertEqual(all.counts.all, 6)
        XCTAssertEqual(all.counts.favourites, 1)
        XCTAssertEqual(all.counts.stores, ["STEAM": 6, "EPIC": 6])

        var recent = StoreScreenCriteria()
        recent.sort = .lastPlayed
        XCTAssertEqual(StoreCatalogSelection(games: games, criteria: recent, favoriteIDs: favorites).games.first?.title,
                       "Aimlabs", "Recently Played puts the played game first")

        // Every chip's count is what the grid shows with that chip chosen, under each filter.
        var action = StoreScreenCriteria()
        action.genre = "Action"
        var pinned = StoreScreenCriteria()
        pinned.favoritesOnly = true
        for criteria in [StoreScreenCriteria(), action, pinned] {
            let counts = StoreCatalogSelection(games: games, criteria: criteria, favoriteIDs: favorites).counts
            for collection in [LibraryCollection.all, .favourites, .store("STEAM"), .store("EPIC")] {
                let shown = StoreCatalogSelection(games: games, criteria: criteria.showing(collection),
                                                  favoriteIDs: favorites).games
                XCTAssertEqual(counts.count(for: collection), shown.count, "\(collection) with \(criteria)")
                XCTAssertTrue(criteria.showing(collection).isShowing(collection))
            }
        }
        let actionGames = StoreCatalogSelection(games: games, criteria: action, favoriteIDs: favorites).games
        XCTAssertEqual(actionGames.count, 3)
        XCTAssertTrue(actionGames.allSatisfy { $0.genre == "Action" })
        // A store chip keeps the sheet's filters and sort but leaves Favourites.
        var sorted = pinned
        sorted.sort = .genre
        sorted.genre = "Action"
        let steam = sorted.showing(.store("STEAM"))
        XCTAssertEqual(steam.storefront, "STEAM")
        XCTAssertFalse(steam.favoritesOnly)
        XCTAssertEqual(steam.genre, "Action")
        XCTAssertEqual(steam.sort, .genre)
    }

    @MainActor
    func testStoreSubtitleAndChipsMatchDisplayedGames() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        let titles = Set(store.allGames.map(\.title))

        func read(_ host: UIViewController) -> (subtitle: [Int], posters: Int, chips: [String: NSObject]) {
            var subtitle: [Int] = []
            var posters = 0
            var chips: [String: NSObject] = [:]
            for element in accessibilityElements(in: host.view) {
                let label = element.accessibilityLabel ?? ""
                if label.hasPrefix("Store, "), element.accessibilityTraits.contains(.header) {
                    subtitle = label.split(whereSeparator: { !$0.isNumber }).compactMap { Int($0) }
                } else if element.accessibilityHint == "Opens game details",
                          titles.contains(String(label.prefix { $0 != "," })) {
                    posters += 1
                } else if element.accessibilityTraits.contains(.button),
                          let comma = label.range(of: ", ", options: .backwards),
                          Int(label[comma.upperBound...]) != nil {
                    chips[label] = element
                }
            }
            return (subtitle, posters, chips)
        }
        func settle(_ host: UIViewController) async throws {
            try await Task.sleep(nanoseconds: 600_000_000)
            host.view.layoutIfNeeded()
        }

        let (window, host) = try hostInWindow(storePage(store), size: CGSize(width: 393, height: 1400))
        defer { window.isHidden = true; window.rootViewController = nil }
        try await settle(host)
        let all = read(host)
        let steam = storeDisplayName("STEAM"), epic = storeDisplayName("EPIC")
        XCTAssertEqual(Set(all.chips.keys), ["All, 6", "Favourites, 1", "\(steam), 6", "\(epic), 6"])
        XCTAssertEqual(all.subtitle, [6], "the whole catalog: \"6 games\"")
        XCTAssertEqual(all.posters, 6)
        let labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        XCTAssertEqual(labels.filter { $0 == "Filters" }.count, 1, "one filter entry point: \(labels)")
        XCTAssertTrue(labels.contains("Search games"))
        for retired in ["Sort", "Clear"] {
            XCTAssertFalse(labels.contains(retired), "\(retired) belonged to the old catalog controls")
        }

        let favourites = try XCTUnwrap(all.chips["Favourites, 1"])
        XCTAssertTrue(favourites.accessibilityActivate())
        try await settle(host)
        let pinned = read(host)
        XCTAssertEqual(pinned.posters, 1)
        XCTAssertEqual(pinned.subtitle, [1, 6], "\"1 of 6 games\"")

        // Store search narrows the grid, header and chips together, and leaves Library's alone.
        let all2 = try XCTUnwrap(read(host).chips["All, 6"])
        XCTAssertTrue(all2.accessibilityActivate())
        store.searchText = "Night"
        try await settle(host)
        let searched = read(host)
        XCTAssertEqual(searched.posters, 1)
        XCTAssertEqual(searched.subtitle, [1, 6])
        XCTAssertNotNil(searched.chips["All, 1"])

        let library = LibraryView().environmentObject(store)
            .environmentObject(CatalogControllerShortcutCoordinator())
            .openNowTheme(store.settings)
        let (libraryWindow, libraryHost) = try hostInWindow(library, size: CGSize(width: 393, height: 1400))
        defer { libraryWindow.isHidden = true; libraryWindow.rootViewController = nil }
        try await settle(libraryHost)
        let libraryHeader = accessibilityElements(in: libraryHost.view).first {
            $0.accessibilityTraits.contains(.header) && $0.accessibilityLabel?.hasPrefix("Library, ") == true
        }
        XCTAssertEqual(libraryHeader?.accessibilityLabel, "Library, 6 games", "Store search does not narrow Library")
        XCTAssertEqual(store.searchText, "Night", "Library does not touch Store search")
        store.searchText = ""
    }

    /// Store and Library open the same `CatalogFilterSheet`, each with its own sort.
    @MainActor
    func testStoreAndLibraryShareFilterSheet() async throws {
        let storeSheet: CatalogFilterSheet<CatalogSortMode>.Type = CatalogFilterSheet<CatalogSortMode>.self
        let librarySheet: CatalogFilterSheet<LibraryOrder>.Type = CatalogFilterSheet<LibraryOrder>.self
        XCTAssertEqual(String(describing: storeSheet).prefix { $0 != "<" },
                       String(describing: librarySheet).prefix { $0 != "<" })

        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        let (window, host) = try hostInWindow(storePage(store), size: CGSize(width: 393, height: 1400))
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 500_000_000)
        host.view.layoutIfNeeded()
        let filters = try XCTUnwrap(accessibilityElements(in: host.view).first { $0.accessibilityLabel == "Filters" })
        XCTAssertTrue(filters.accessibilityActivate())
        try await Task.sleep(nanoseconds: 1_000_000_000)
        let presented = try XCTUnwrap(host.presentedViewController, "Filters opens a sheet")
        presented.view.layoutIfNeeded()
        let labels = accessibilityElements(in: presented.view).compactMap(\.accessibilityLabel)
        for expected in ["Filter & sort", "Title", "Recently Played", "Genre", "Platform", "All stores", "Steam, 6",
                         "All genres", "Action", "Touch controls", "Grid", "List", "Done"] {
            XCTAssertTrue(labels.contains(expected), "\(expected) missing from \(labels)")
        }
        presented.dismiss(animated: false)
    }

    /// With the session chip beside the profile chip on narrow phones, the Store header still
    /// draws its count (the compact "N" or "N/M" form when the full one does not fit).
    @MainActor
    func testStoreHeaderDrawsTheCountBesideTheSessionChip() async throws {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview()
        store.installDebugActiveSessionPreview(ready: false)
        let identifierPrefix = "OpenNOWPageHeader.subtitle="
        var pinned = StoreScreenCriteria()
        pinned.favoritesOnly = true
        for size in [DynamicTypeSize.large, .xxxLarge] {
            for width in [375.0, 402.0] {
                for (name, criteria) in [("all", StoreScreenCriteria()), ("Favourites", pinned)] {
                    let (window, host) = try hostInWindow(storePage(store, criteria: criteria, size: size),
                                                          size: CGSize(width: width, height: 900))
                    defer { window.isHidden = true; window.rootViewController = nil }
                    try await Task.sleep(nanoseconds: 600_000_000)
                    host.view.layoutIfNeeded()
                    let context = "\(name) at \(Int(width)) pt, \(size)"
                    let elements = accessibilityElements(in: host.view)
                    XCTAssertTrue(elements.contains { $0.accessibilityLabel?.hasPrefix("Session, ") == true }, context)
                    let header = try XCTUnwrap(elements.first {
                        $0.accessibilityTraits.contains(.header) && $0.accessibilityLabel?.hasPrefix("Store, ") == true
                    }, context)
                    let identifier = header.value(forKey: "accessibilityIdentifier") as? String ?? ""
                    XCTAssertTrue(identifier.hasPrefix(identifierPrefix), "\(context): \(identifier)")
                    let drawn = String(identifier.dropFirst(identifierPrefix.count))
                    let numbers = { (text: String) in text.split(whereSeparator: { !$0.isNumber }).compactMap { Int($0) } }
                    XCTAssertFalse(drawn.isEmpty, "\(context): the header draws no count")
                    XCTAssertEqual(numbers(drawn), numbers(header.accessibilityLabel ?? ""), "\(context): drawn \"\(drawn)\"")
                    XCTAssertEqual(numbers(drawn), name == "all" ? [6] : [1, 6], context)
                    XCTAssertLessThanOrEqual(header.accessibilityFrame.maxX, width, context)
                }
            }
        }
    }

    /// Equal columns wrap when the widest label does not fit in its share of one row, so a long
    /// option such as "Recently Played" is never truncated beside short ones.
    func testUniformWrapLayoutGivesTheWidestLabelItsWidth() {
        let layout = OpenNOWWrapLayout(spacing: 4, uniformColumns: true)
        let arranged = layout.arrange(idealWidths: [54, 140, 66, 88], width: 330) { _, _ in 36 }
        XCTAssertEqual(Set(arranged.frames.map(\.minY)).count, 2, "two rows of two")
        XCTAssertTrue(arranged.frames.allSatisfy { $0.width >= 140 }, "\(arranged.frames)")
        let fits = layout.arrange(idealWidths: [54, 70, 66, 60], width: 330) { _, _ in 36 }
        XCTAssertEqual(Set(fits.frames.map(\.minY)).count, 1)
    }

    /// The Store grid follows the spec's columns at the default card settings, and the Card Size
    /// setting still changes how many fit.
    func testPosterGridColumnsFollowCardSettings() {
        func count(_ horizontal: UserInterfaceSizeClass, _ vertical: UserInterfaceSizeClass, _ scale: CGFloat) -> Int {
            let columns = OpenNOWPosterMetrics.gridColumns(horizontal: horizontal, vertical: vertical, spacing: 12, scale: scale)
            return columns.count
        }
        XCTAssertEqual(OpenNOWPosterMetrics.gridScale(compact: true, scale: 1), 1)
        XCTAssertEqual(count(.compact, .regular, 1), 3, "three columns on an iPhone in portrait")
        XCTAssertEqual(count(.compact, .regular, OpenNOWPosterMetrics.gridScale(compact: true, scale: 1.4)), 2)
        XCTAssertEqual(count(.compact, .regular, OpenNOWPosterMetrics.gridScale(compact: true, scale: 0.75)), 4)
        XCTAssertEqual(count(.compact, .regular, OpenNOWPosterMetrics.gridScale(compact: false, scale: 1)), 3)
        XCTAssertEqual(count(.compact, .compact, 1), 1, "one adaptive item in landscape")
    }
}

// MARK: - Redesign step 1g: Game details

extension OpenNOWiOSParityTests {
    @MainActor
    private func detailsSheetLabels(_ store: OpenNOWStore, game: CloudGame) async throws
        -> (window: UIWindow, buttons: [NSObject], labels: [String]) {
        let sheet = GameLaunchDetailsSheet(game: game) { _ in }
            .environmentObject(store)
            .openNowTheme(store.settings)
        let (window, host) = try hostInWindow(sheet)
        try await Task.sleep(nanoseconds: 500_000_000)
        host.view.layoutIfNeeded()
        let elements = accessibilityElements(in: host.view)
        return (window, elements.filter { $0.accessibilityTraits.contains(.button) },
                elements.compactMap(\.accessibilityLabel))
    }

    @MainActor
    func testDetailsFactsHiddenWithoutLocalHistory() async throws {
        let game = OpenNOWStore.debugStorePreviewGames[0]
        let serverOnly = GameDetailsFacts(game: game, localRecords: [])
        XCTAssertNotNil(serverOnly.lastPlayed, "LAST PLAYED comes from the launch options")
        XCTAssertFalse(serverOnly.showsLocalHistory)
        XCTAssertNil(serverOnly.localHours)
        XCTAssertNil(serverOnly.localSessions)
        XCTAssertTrue(GameDetailsFacts(game: OpenNOWStore.debugStorePreviewGames[1], localRecords: []).isEmpty,
                      "no server date and no local history: no facts at all")

        let start = Date(timeIntervalSince1970: 1_000_000)
        var first = StreamSessionRecord(gameTitle: game.title, resolution: "1920x1080", targetFPS: 60, codec: "H264",
                                        hdr: false, transport: "native", at: start)
        first.endedAt = start.addingTimeInterval(3_600)
        var second = StreamSessionRecord(gameTitle: game.title.uppercased(), resolution: "1920x1080", targetFPS: 60,
                                         codec: "H264", hdr: false, transport: "native", at: start)
        second.endedAt = start.addingTimeInterval(1_800)
        let local = GameDetailsFacts(game: game, localRecords: [first, second])
        XCTAssertEqual(local.localSessions, 2)
        XCTAssertEqual(local.localHours, 1.5.formatted(.number.precision(.fractionLength(1))))
        XCTAssertEqual(GameDetailsFacts.hoursText(36_000), "10")

        let defaults = try XCTUnwrap(UserDefaults(suiteName: "details-history-\(UUID().uuidString)"))
        let history = StreamSessionHistoryStore(defaults: defaults)
        history.update(first, force: true)
        var other = StreamSessionRecord(gameTitle: "Another Game", resolution: "1920x1080", targetFPS: 60,
                                        codec: "H264", hdr: false, transport: "native", at: start)
        other.endedAt = start
        history.update(other, force: true)
        XCTAssertEqual(history.records(forGameTitle: game.title.lowercased()).map(\.id), [first.id])

        // The rendered sheet: no ON THIS DEVICE group for a game this device never streamed.
        let store = OpenNOWStore()
        let unplayed = Self.makeGame(title: "Details Facts \(UUID().uuidString)", controls: [], options: [
            GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil, libraryStatus: "NOT_OWNED"),
        ])
        var result = try await detailsSheetLabels(store, game: unplayed)
        XCTAssertFalse(result.labels.contains { $0.localizedCaseInsensitiveContains("on this device") }, "\(result.labels)")
        XCTAssertFalse(result.labels.contains { $0.hasPrefix("Last played") })
        result.window.isHidden = true
        result.window.rootViewController = nil

        var played = StreamSessionRecord(gameTitle: unplayed.title, resolution: "1920x1080", targetFPS: 60,
                                         codec: "H264", hdr: false, transport: "native", at: start)
        played.endedAt = start.addingTimeInterval(1_800)
        store.sessionHistory.update(played)
        defer {
            if let index = store.sessionHistory.records.firstIndex(where: { $0.id == played.id }) {
                store.sessionHistory.delete(at: IndexSet(integer: index))
            }
        }
        result = try await detailsSheetLabels(store, game: unplayed)
        defer { result.window.isHidden = true; result.window.rootViewController = nil }
        XCTAssertTrue(result.labels.contains { $0.hasPrefix("On this device") && $0.contains("1 session") },
                      "\(result.labels)")
    }

    @MainActor
    func testDetailsArtworkIsNotAButton() async throws {
        let store = OpenNOWStore()
        store.installDebugStorePreview()
        let game = OpenNOWStore.debugStorePreviewGames[0]
        let result = try await detailsSheetLabels(store, game: game)
        defer { result.window.isHidden = true; result.window.rootViewController = nil }
        let buttons = result.buttons.compactMap(\.accessibilityLabel)

        XCTAssertFalse(buttons.contains { $0.localizedCaseInsensitiveContains(game.title) },
                       "neither the artwork nor anything else is a button named after the game: \(buttons)")
        XCTAssertEqual(buttons.filter { $0.hasPrefix("Play") }, ["Play"], "one Play, in the pinned bar: \(buttons)")
        XCTAssertEqual(result.labels.filter { $0 == game.title }.count, 1, "the title appears once: \(result.labels)")
        for expected in ["Close", "More Options", "Pin to Home", "Steam", storeDisplayName("EPIC"), "Open streaming settings"] {
            XCTAssertTrue(buttons.contains(expected), "\(expected) is missing: \(buttons)")
        }
        XCTAssertFalse(buttons.contains("Choose launcher"), "the PLAY ON chips replace the launcher picker")

        // PLAY ON: the owned Steam version is chosen first and reads as owned.
        let steam = try XCTUnwrap(result.buttons.first { $0.accessibilityLabel == "Steam" })
        XCTAssertTrue(steam.accessibilityTraits.contains(.selected))
        XCTAssertEqual(steam.accessibilityValue, "Owned")
        let epic = try XCTUnwrap(result.buttons.first { $0.accessibilityLabel == storeDisplayName("EPIC") })
        XCTAssertEqual(epic.accessibilityValue, "Not in library")

        // Settings → Streaming asks the shell for Settings › Stream.
        let link = try XCTUnwrap(result.buttons.first { $0.accessibilityLabel == "Open streaming settings" })
        XCTAssertTrue(link.accessibilityActivate())
        XCTAssertEqual(store.pendingSettingsRoute, .stream)
    }

    /// The settings circle beside the star swaps the details for the game's stream settings in
    /// the same sheet, and back: the editor and the details' summary never show together.
    @MainActor
    func testDetailsStreamSettingsReplaceTheDetailsInPlace() async throws {
        let store = OpenNOWStore()
        store.installDebugStorePreview()
        let game = OpenNOWStore.debugStorePreviewGames[0]
        // In memory only: nothing here saves settings.
        store.settings.gameStreamOverrides[catalogStableGameKey(game)] = GameStreamOverride(fps: 30)
        let sheet = GameLaunchDetailsSheet(game: game) { _ in }
            .environmentObject(store)
            .openNowTheme(store.settings)
        let (window, host) = try hostInWindow(sheet)
        defer { window.isHidden = true; window.rootViewController = nil }
        func elements() async throws -> [NSObject] {
            try await Task.sleep(nanoseconds: 500_000_000)
            host.view.layoutIfNeeded()
            return accessibilityElements(in: host.view)
        }
        func button(_ label: String, in elements: [NSObject]) -> NSObject? {
            elements.first { $0.accessibilityLabel == label && $0.accessibilityTraits.contains(.button) }
        }

        var shown = try await elements()
        var settings = try XCTUnwrap(button("Stream Settings for This Game", in: shown), "\(shown.compactMap(\.accessibilityLabel))")
        XCTAssertEqual(settings.accessibilityValue, "Custom")
        XCTAssertFalse(settings.accessibilityTraits.contains(.selected))
        XCTAssertNotNil(button("More Options", in: shown))
        XCTAssertNil(button("Reset to Default Settings", in: shown), "no editor on the details face")

        XCTAssertTrue(settings.accessibilityActivate())
        shown = try await elements()
        let labels = shown.compactMap(\.accessibilityLabel)
        settings = try XCTUnwrap(button("Stream Settings for This Game", in: shown), "\(labels)")
        XCTAssertTrue(settings.accessibilityTraits.contains(.selected))
        XCTAssertNotNil(button("Back", in: shown))
        XCTAssertNotNil(button("Close", in: shown))
        XCTAssertNotNil(button("Play", in: shown), "Play stays in the bar")
        XCTAssertNotNil(button("Reset to Default Settings", in: shown))
        XCTAssertNil(button("More Options", in: shown), "the details' menu goes with them")
        XCTAssertNil(button("Steam", in: shown), "the details are gone: \(labels)")
        XCTAssertFalse(labels.contains { $0.hasPrefix("Picture") }, "no request summary beside the editor: \(labels)")
        for field in GameStreamSettingsField.allCases {
            XCTAssertTrue(labels.contains(field.title), "\(field.title) is missing: \(labels)")
        }

        XCTAssertTrue(try XCTUnwrap(button("Back", in: shown)).accessibilityActivate())
        shown = try await elements()
        XCTAssertNotNil(button("Steam", in: shown))
        XCTAssertNil(button("Reset to Default Settings", in: shown))
        settings = try XCTUnwrap(button("Stream Settings for This Game", in: shown))
        XCTAssertFalse(settings.accessibilityTraits.contains(.selected))
    }

    @MainActor
    func testDetailsDescriptionCollapsesOnlyWhenLongerThanThreeLines() async throws {
        let store = OpenNOWStore()
        func game(_ description: String) -> CloudGame {
            CloudGame(id: "description-\(description.count)", title: "Description Test", genre: "", platform: "",
                icon: "", imageUrl: nil, launchAppId: nil, launchOptions: [], uuid: nil, summary: nil,
                longDescription: description, publisher: nil, developer: nil, releaseDate: nil, featureLabels: nil,
                tags: nil, stores: nil, playType: nil, membershipTierLabel: nil, catalogSectionId: nil,
                catalogSectionTitle: nil, contentRatings: nil)
        }
        var result = try await detailsSheetLabels(store, game: game("A short line."))
        XCTAssertFalse(result.labels.contains("Show full description"), "\(result.labels)")
        result.window.isHidden = true
        result.window.rootViewController = nil

        let long = Array(repeating: "A long description that keeps going well past three lines.", count: 8)
            .joined(separator: " ")
        result = try await detailsSheetLabels(store, game: game(long))
        defer { result.window.isHidden = true; result.window.rootViewController = nil }
        let more = try XCTUnwrap(result.buttons.first { $0.accessibilityLabel == "Show full description" },
                                 "\(result.labels)")
        XCTAssertTrue(more.accessibilityActivate())
        try await Task.sleep(nanoseconds: 300_000_000)
        let host = try XCTUnwrap(result.window.rootViewController)
        XCTAssertTrue(accessibilityElements(in: host.view).contains { $0.accessibilityLabel == "Show less description" })
    }

    func testDetailsLaunchRequestsAndOwnershipComeFromExistingData() {
        var settings = AppSettings.default
        settings.preferredCodec = "AV1"
        settings.preferredColorQuality = StreamColorQuality.tenBit420.rawValue
        settings.preferredRegion = ""
        let regions = [StreamRegion(name: "Frankfurt", url: "https://eu-central.example")]
        var requests = GameDetailsLaunchRequests(settings: settings, membershipTier: nil, regions: regions)
        XCTAssertEqual(requests.codec, "AV1 · 10-bit · 4:2:0")
        XCTAssertEqual(requests.region, "Automatic region")
        XCTAssertNotNil(requests.picture.range(of: #"^(\d+p|4K) · \d+ FPS$"#, options: .regularExpression),
                        requests.picture)
        settings.preferredRegion = "https://eu-central.example"
        settings.preferredColorQuality = StreamColorQuality.eightBit444.rawValue
        requests = GameDetailsLaunchRequests(settings: settings, membershipTier: nil, regions: regions)
        XCTAssertEqual(requests.region, "Frankfurt")
        XCTAssertEqual(requests.codec, "AV1 · 8-bit · 4:4:4")
        settings.preferredRegion = "https://gone.example"
        XCTAssertEqual(GameDetailsLaunchRequests(settings: settings, membershipTier: nil, regions: regions).region,
                       "Saved region")

        let owned = GameLaunchOption(storefront: "STEAM", appId: "1", supportedControls: nil, libraryStatus: "MANUAL")
        let notOwned = GameLaunchOption(storefront: "EPIC", appId: "2", supportedControls: nil, libraryStatus: "NOT_OWNED")
        let unknown = GameLaunchOption(storefront: "GOG", appId: "3", supportedControls: nil)
        XCTAssertEqual(GameDetailsOwnership.of(owned, launcherCount: 2, gameInLibrary: false), .owned)
        XCTAssertEqual(GameDetailsOwnership.of(notOwned, launcherCount: 2, gameInLibrary: true), .notInLibrary)
        XCTAssertNil(GameDetailsOwnership.of(unknown, launcherCount: 2, gameInLibrary: true))
        XCTAssertEqual(GameDetailsOwnership.of(unknown, launcherCount: 1, gameInLibrary: true), .owned)
        XCTAssertNil(GameDetailsOwnership.of(unknown, launcherCount: 1, gameInLibrary: false))
    }
}

// MARK: - In-stream drawer

extension OpenNOWiOSParityTests {
    @MainActor
    private func makeDrawerCoordinator(settings: AppSettings = .default,
                                       onClose: @escaping () -> Void = {},
                                       onReopen: (() -> Void)? = nil,
                                       onEndSession: @escaping () -> Void = {}) -> NativeStreamCoordinator {
        NativeStreamCoordinator(
            session: Self.makeActiveSession(game: Self.makeGame(title: "Drawer", controls: []), status: 3),
            settings: settings, membershipTier: "ULTIMATE", sessionHistory: nil,
            onTouchLayoutChange: { _, _ in }, onStreamerPreferencesChange: { _ in },
            onStreamSharpeningChange: { _, _ in }, onFingerMouseEnabledChange: { _ in },
            onPhoneRumbleFallbackChange: { _ in }, onStreamTutorialCompleted: {},
            onControllerTouchPromptDismissed: {}, onStatsOverlayChange: { _ in },
            onTransportStable: {}, onSelectedVideoProfileRetry: { _ in }, onRuntimeSample: { _ in },
            onSettingsChange: { _ in }, onBuildBugReportDeck: { BugReportPreflightDeck() },
            onSubmitBugReport: { _, _ in .failure(BugReportError.invalid("Test")) },
            onClose: onClose, onRetry: nil, onReopen: onReopen, onEndSession: onEndSession)
    }

    @MainActor
    private func hostDrawer(_ coordinator: NativeStreamCoordinator, size: DynamicTypeSize,
                            page: NativeStreamControlsPanel.Tab = .quick,
                            navigator: NativeStreamControllerHUDNavigator? = nil,
                            console: ConsoleMetrics? = nil) async throws
        -> (UIWindow, UIHostingController<AnyView>) {
        let drawer = AnyView(NativeStreamControlsPanel(coordinator: coordinator, initialPage: page,
                                                       controllerNavigator: navigator)
            .dynamicTypeSize(size)
            .openNowTheme(AppSettings.default)
            .environment(\.openNowShellMode, console == nil ? .touch : .console)
            .environment(\.openNowConsoleMetrics, console ?? .pad))
        // iPhone 17 Pro in landscape, where streaming always runs.
        let (window, host) = try hostInWindow(drawer, size: CGSize(width: 874, height: 402))
        try await Task.sleep(nanoseconds: 400_000_000)
        return (window, host)
    }

    @MainActor
    private func drawerElement(_ label: String, in host: UIViewController) -> NSObject? {
        accessibilityElements(in: host.view).first { $0.accessibilityLabel == label }
    }

    func testDrawerWidthIsMinOfFourHundredAndFortySixPercent() {
        XCTAssertEqual(NativeStreamControlsPanel.drawerWidth(forScreenWidth: 874), 400)
        XCTAssertEqual(NativeStreamControlsPanel.drawerWidth(forScreenWidth: 1366), 400)
        XCTAssertEqual(NativeStreamControlsPanel.drawerWidth(forScreenWidth: 800), 368, accuracy: 0.001)
        // A narrow window keeps a usable drawer instead of 46 % of almost nothing.
        XCTAssertEqual(NativeStreamControlsPanel.drawerWidth(forScreenWidth: 320), 300)
    }

    /// Console mode (§12 step 3h) takes the session guide's panel on the console canvas, but never
    /// shrinks the drawer below the touch width or its targets below 48 pt.
    func testConsoleDrawerMetricsFollowTheSessionGuide() {
        let pad = NativeStreamDrawerMetrics(console: .pad)
        let phone = NativeStreamDrawerMetrics(console: .phone)
        let touch = NativeStreamDrawerMetrics.touch
        XCTAssertEqual(NativeStreamDrawerMetrics(shellMode: .touch, console: .pad), touch)
        XCTAssertEqual(NativeStreamDrawerMetrics(shellMode: .console, console: .phone), phone)

        XCTAssertEqual(pad.width(forScreenWidth: 1376), 434)
        XCTAssertEqual(pad.width(forScreenWidth: 1180), 434)
        // A narrow iPad window falls back to the touch drawer rather than squeezing the guide.
        XCTAssertEqual(pad.width(forScreenWidth: 500), touch.width(forScreenWidth: 500))
        XCTAssertEqual(phone.width(forScreenWidth: 874), 400, "the touch width is already wider than the guide")
        XCTAssertEqual(touch.width(forScreenWidth: 874), 400)

        XCTAssertEqual([pad.edgeInset, pad.radius, pad.contentInset, pad.tileHeight, pad.tileRadius, pad.rowRadius],
                       [34, 28, 23, 83, 17, 15])
        XCTAssertEqual([phone.edgeInset, phone.radius, phone.contentInset, phone.tileHeight, phone.tileRadius,
                        phone.rowRadius], [24, 20, 17, 64, 12, 11])
        // Guide rows: 64 px high but never under 48 pt, 20 px inside, 8 px apart.
        XCTAssertEqual([pad.rowMinHeight, pad.rowPadding, pad.rowSpacing], [48, 14, 6])
        XCTAssertEqual([phone.rowMinHeight, phone.rowPadding, phone.rowSpacing], [48, 10, 4])
        XCTAssertEqual([touch.edgeInset, touch.radius, touch.contentInset, touch.tileHeight, touch.tileRadius],
                       [10, OpenNOWRadius.drawer, 12, 64, OpenNOWRadius.panel])
    }

    @MainActor
    func testConsoleDrawerKeepsTargetsAndFooter() async throws {
        let labels = ["Back to game", "Audio", "Stats", "Touch pad", "Immersive", "Stay awake",
                      "Keyboard", "Escape", "Stream", "Picture", "Report a problem", "Leave stream", "End session…"]
        for size in [DynamicTypeSize.large, .accessibility3] {
            let coordinator = makeDrawerCoordinator()
            let (window, host) = try await hostDrawer(coordinator, size: size, console: .phone)
            defer { window.isHidden = true; window.rootViewController = nil }
            let elements = accessibilityElements(in: host.view)
            for label in labels {
                let element = try XCTUnwrap(elements.first { ($0.accessibilityLabel ?? "").hasPrefix(label) },
                                            "\(label) missing at \(size)")
                XCTAssertGreaterThanOrEqual(element.accessibilityFrame.height, 48 - 0.5, "\(label) at \(size)")
                XCTAssertGreaterThanOrEqual(element.accessibilityFrame.width, 48 - 0.5, "\(label) at \(size)")
            }
            for label in ["Leave stream", "End session…"] {
                let frame = try XCTUnwrap(drawerElement(label, in: host)).accessibilityFrame
                XCTAssertTrue(window.bounds.contains(frame), "\(label) must be on screen at \(size): \(frame)")
            }
        }
    }

    @MainActor
    func testDrawerFooterAlwaysReachable() async throws {
        for size in [DynamicTypeSize.large, .accessibility3, .accessibility5] {
            for page in [NativeStreamControlsPanel.Tab.quick, .touch] {
                let coordinator = makeDrawerCoordinator()
                let (window, host) = try await hostDrawer(coordinator, size: size, page: page)
                defer { window.isHidden = true; window.rootViewController = nil }
                for label in ["Leave stream", "End session…"] {
                    let button = try XCTUnwrap(drawerElement(label, in: host), "\(label) missing at \(size), \(page)")
                    let frame = button.accessibilityFrame
                    XCTAssertTrue(window.bounds.contains(frame),
                                  "\(label) must be on screen without scrolling at \(size), \(page): \(frame)")
                    XCTAssertGreaterThanOrEqual(frame.height, 48 - 0.5, "\(label) at \(size)")
                    XCTAssertGreaterThanOrEqual(frame.width, 48 - 0.5, "\(label) at \(size)")
                }
                if page == .quick {
                    let back = try XCTUnwrap(drawerElement("Back to game", in: host))
                    XCTAssertGreaterThanOrEqual(back.accessibilityFrame.height, 48 - 0.5)
                }
            }
        }
    }

    /// The stream's root ignores the safe area (ContentView's `.ignoresSafeArea()` on
    /// StreamerView), so the drawer must still clear the Dynamic Island, the rounded corners
    /// and the home indicator from the window's real insets.
    @MainActor
    func testDrawerClearsSafeAreaUnderIgnoresSafeArea() async throws {
        for ignoring in [true, false] {
            let coordinator = makeDrawerCoordinator()
            let panel = NativeStreamControlsPanel(coordinator: coordinator)
                .openNowTheme(AppSettings.default)
            let root = ignoring ? AnyView(ZStack { panel }.ignoresSafeArea()) : AnyView(panel)
            let (window, host) = try hostInWindow(root, size: CGSize(width: 874, height: 402))
            defer { window.isHidden = true; window.rootViewController = nil }
            // iPhone 17 Pro in landscape with the Dynamic Island on the leading side.
            host.additionalSafeAreaInsets = UIEdgeInsets(top: 0, left: 62, bottom: 20, right: 62)
            window.layoutIfNeeded()
            try await Task.sleep(nanoseconds: 500_000_000)
            let safe = window.bounds.inset(by: host.view.safeAreaInsets)
            XCTAssertGreaterThanOrEqual(host.view.safeAreaInsets.left, 62)
            XCTAssertGreaterThanOrEqual(host.view.safeAreaInsets.bottom, 20)

            for label in ["Back to game", "Audio", "Leave stream", "End session…"] {
                let frame = try XCTUnwrap(drawerElement(label, in: host), "\(label), ignoring \(ignoring)")
                    .accessibilityFrame
                XCTAssertGreaterThanOrEqual(frame.minX, safe.minX - 0.5,
                    "\(label) sits under the leading inset (ignoring \(ignoring)): \(frame) vs \(safe)")
                XCTAssertGreaterThanOrEqual(frame.minY, safe.minY - 0.5, "\(label), ignoring \(ignoring)")
                XCTAssertLessThanOrEqual(frame.maxY, safe.maxY + 0.5,
                    "\(label) sits over the home indicator (ignoring \(ignoring)): \(frame) vs \(safe)")
            }
            // Still min(400, 46 %) of the screen, not of the safe width.
            let back = try XCTUnwrap(drawerElement("Back to game", in: host)).accessibilityFrame
            XCTAssertLessThan(back.maxX, safe.minX + 400, "ignoring \(ignoring): \(back)")
        }
    }

    @MainActor
    func testDrawerRootTargetsAreAtLeastFortyEightPoints() async throws {
        let coordinator = makeDrawerCoordinator()
        let (window, host) = try await hostDrawer(coordinator, size: .large)
        defer { window.isHidden = true; window.rootViewController = nil }
        let labels = ["Back to game", "Audio", "Stats", "Touch pad", "Immersive", "Stay awake",
                      "Keyboard", "Escape", "Enter", "Delete", "Stream", "Picture", "Controller", "Touch",
                      "Mouse", "Report a problem", "Leave stream", "End session…"]
        let elements = accessibilityElements(in: host.view)
        for label in labels {
            let element = try XCTUnwrap(elements.first { ($0.accessibilityLabel ?? "").hasPrefix(label) },
                                        "\(label) missing: \(elements.compactMap(\.accessibilityLabel))")
            XCTAssertGreaterThanOrEqual(element.accessibilityFrame.height, 48 - 0.5, label)
            XCTAssertGreaterThanOrEqual(element.accessibilityFrame.width, 48 - 0.5, label)
        }
        // The old 34 pt header pills are gone.
        for removed in ["Exit", "Done", "Expand controls", "Collapse controls"] {
            XCTAssertNil(drawerElement(removed, in: host), "\(removed) should be removed")
        }
    }

    @MainActor
    func testEndSessionRequiresConfirmation() async throws {
        var ended = 0
        var closed = 0
        let coordinator = makeDrawerCoordinator(onClose: { closed += 1 }, onEndSession: { ended += 1 })
        let (window, host) = try await hostDrawer(coordinator, size: .large)
        defer { window.isHidden = true; window.rootViewController = nil }

        // End session… only asks, with desktop's copy.
        XCTAssertTrue(try XCTUnwrap(drawerElement("End session…", in: host)).accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertEqual(ended, 0)
        var labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        XCTAssertTrue(labels.contains("End this cloud session?"), "\(labels)")
        XCTAssertTrue(labels.contains("Your game will close on the remote rig. This session cannot be resumed after it ends."))
        XCTAssertTrue(labels.contains("Keep playing"))
        XCTAssertFalse(labels.contains("Back to game"), "the drawer is hidden from VoiceOver behind the card: \(labels)")

        // Keep playing cancels without ending anything.
        XCTAssertTrue(try XCTUnwrap(drawerElement("Keep playing", in: host)).accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        XCTAssertFalse(labels.contains("End this cloud session?"), "\(labels)")
        XCTAssertEqual(ended, 0)

        // Confirming ends the session once, and is not the same as leaving.
        XCTAssertTrue(try XCTUnwrap(drawerElement("End session…", in: host)).accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        let confirm = try XCTUnwrap(drawerElement("End session", in: host))
        XCTAssertGreaterThanOrEqual(confirm.accessibilityFrame.height, 48 - 0.5)
        XCTAssertTrue(confirm.accessibilityActivate())
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertEqual(ended, 1)
        XCTAssertEqual(closed, 0)
    }

    @MainActor
    func testLeaveStreamClosesWithoutEndingTheSession() async throws {
        var ended = 0
        var closed = 0
        let coordinator = makeDrawerCoordinator(onClose: { closed += 1 }, onEndSession: { ended += 1 })
        let (window, host) = try await hostDrawer(coordinator, size: .large)
        defer { window.isHidden = true; window.rootViewController = nil }
        let leave = try XCTUnwrap(drawerElement("Leave stream", in: host))
        XCTAssertEqual(leave.accessibilityHint, "The session keeps running. Rejoin from Home.")
        XCTAssertTrue(leave.accessibilityActivate())
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertEqual(closed, 1)
        XCTAssertEqual(ended, 0)
    }

    @MainActor
    func testDrawerOpensSubPagesAndComesBack() async throws {
        let coordinator = makeDrawerCoordinator()
        let (window, host) = try await hostDrawer(coordinator, size: .large)
        defer { window.isHidden = true; window.rootViewController = nil }
        XCTAssertTrue(try XCTUnwrap(drawerElement("Stats", in: host)).accessibilityTraits.contains(.button))
        let statsRow = try XCTUnwrap(accessibilityElements(in: host.view).last { $0.accessibilityLabel == "Stats" })
        XCTAssertTrue(statsRow.accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNil(drawerElement("Back to game", in: host), "a sub-page replaces the root")
        XCTAssertNotNil(drawerElement("Leave stream", in: host), "the footer stays on sub-pages")
        let back = try XCTUnwrap(drawerElement("Back", in: host))
        XCTAssertGreaterThanOrEqual(back.accessibilityFrame.width, 48 - 0.5)
        XCTAssertGreaterThanOrEqual(back.accessibilityFrame.height, 48 - 0.5)
        XCTAssertTrue(back.accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNotNil(drawerElement("Back to game", in: host))
    }

    @MainActor
    func testControllerBackLeavesSubPageThenClosesDrawer() async throws {
        let coordinator = makeDrawerCoordinator()
        coordinator.controlsPanelVisible = true
        let (window, host) = try await hostDrawer(coordinator, size: .large, page: .mouse)
        defer { window.isHidden = true; window.rootViewController = nil }
        XCTAssertNil(drawerElement("Back to game", in: host))
        coordinator.controllerHUDInput = NativeStreamControllerHUDInput(command: .back)
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNotNil(drawerElement("Back to game", in: host), "B returns to the drawer root first")
        XCTAssertTrue(coordinator.controlsPanelVisible)

        // With the confirmation open, B cancels it rather than closing the drawer.
        XCTAssertTrue(try XCTUnwrap(drawerElement("End session…", in: host)).accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNotNil(drawerElement("Keep playing", in: host))
        coordinator.controllerHUDInput = NativeStreamControllerHUDInput(command: .back)
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertNil(drawerElement("Keep playing", in: host))
        XCTAssertTrue(coordinator.controlsPanelVisible)

        coordinator.controllerHUDInput = NativeStreamControllerHUDInput(command: .back)
        try await Task.sleep(nanoseconds: 400_000_000)
        XCTAssertFalse(coordinator.controlsPanelVisible, "B on the root closes the drawer")
    }

    /// A choice row acts on the value it shows now: pressing A twice moves two options on, not
    /// one option on from the value the row first appeared with.
    @MainActor
    func testControllerChoiceRowStepsFromCurrentSelection() async throws {
        let coordinator = makeDrawerCoordinator()
        coordinator.controlsPanelVisible = true
        let navigator = NativeStreamControllerHUDNavigator()
        let (window, host) = try await hostDrawer(coordinator, size: .large, page: .stats, navigator: navigator)
        defer { window.isHidden = true; window.rootViewController = nil }
        XCTAssertEqual(coordinator.streamerPreferences.statsPosition, .right)
        let position = try XCTUnwrap(accessibilityElements(in: host.view).first {
            ($0.accessibilityLabel ?? "").hasSuffix("Right")
        }).accessibilityFrame
        for _ in 0..<40 {
            navigator.handle(.down)
            if let selected = navigator.selected, let frame = navigator.frame(of: selected),
               frame.contains(CGPoint(x: position.midX, y: position.midY)) { break }
        }
        navigator.handle(.activate)
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertEqual(coordinator.streamerPreferences.statsPosition, .left)
        navigator.handle(.activate)
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertEqual(coordinator.streamerPreferences.statsPosition, .center)
        navigator.handle(.right)
        try await Task.sleep(nanoseconds: 200_000_000)
        XCTAssertEqual(coordinator.streamerPreferences.statsPosition, .right)
    }

    @MainActor
    func testDrawerEverySubPageOpensAndReturns() async throws {
        let coordinator = makeDrawerCoordinator()
        let (window, host) = try await hostDrawer(coordinator, size: .large)
        defer { window.isHidden = true; window.rootViewController = nil }
        for page in NativeStreamControlsPanel.Tab.subPages {
            // The row, not the toggle tile that shares a word with it ("Stats", "Touch pad").
            let row = try XCTUnwrap(accessibilityElements(in: host.view).last {
                ($0.accessibilityLabel ?? "").hasPrefix(page.title)
            }, "\(page) row missing")
            XCTAssertTrue(row.accessibilityActivate(), "\(page)")
            try await Task.sleep(nanoseconds: 400_000_000)
            let elements = accessibilityElements(in: host.view)
            XCTAssertTrue(elements.contains {
                $0.accessibilityLabel == page.title && $0.accessibilityTraits.contains(.header)
            }, "\(page) page title missing: \(elements.compactMap(\.accessibilityLabel))")
            XCTAssertNil(drawerElement("Back to game", in: host), "\(page) replaces the root")
            XCTAssertTrue(try XCTUnwrap(drawerElement("Back", in: host), "\(page)").accessibilityActivate())
            try await Task.sleep(nanoseconds: 400_000_000)
            XCTAssertNotNil(drawerElement("Back to game", in: host), "Back from \(page) returns to the root")
        }
    }

    @MainActor
    func testDrawerStreamPageBitrateReadsAutoWithMbps() async throws {
        var settings = AppSettings.default
        settings.maxBitrateMbps = 0
        let coordinator = makeDrawerCoordinator(settings: settings, onReopen: {})
        XCTAssertTrue(coordinator.liveStreamQualityAvailable)
        let (window, host) = try await hostDrawer(coordinator, size: .large, page: .stream)
        defer { window.isHidden = true; window.rootViewController = nil }
        let slider = try XCTUnwrap(drawerElement("Max bitrate", in: host))
        XCTAssertTrue(slider.accessibilityTraits.contains(.adjustable))
        XCTAssertEqual(slider.accessibilityValue, "Auto (\(coordinator.liveBitrateMbps(for: 0)) Mbps)")
        XCTAssertGreaterThanOrEqual(slider.accessibilityFrame.height, 48 - 0.5)
        XCTAssertNil(drawerElement("Apply", in: host), "Apply appears only after a change")

        slider.accessibilityIncrement()
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertEqual(slider.accessibilityValue, "5 Mbps")
        let apply = try XCTUnwrap(drawerElement("Apply", in: host))
        XCTAssertNotNil(drawerElement("Reset", in: host))
        XCTAssertGreaterThanOrEqual(apply.accessibilityFrame.height, 48 - 0.5)
        XCTAssertTrue(try XCTUnwrap(drawerElement("Reset", in: host)).accessibilityActivate())
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertNil(drawerElement("Apply", in: host))
        XCTAssertEqual(try XCTUnwrap(drawerElement("Max bitrate", in: host)).accessibilityValue,
                       "Auto (\(coordinator.liveBitrateMbps(for: 0)) Mbps)")
    }

    /// Every control on every drawer page sits inside something the D-pad can select.
    @MainActor
    func testControllerFocusCoversEveryDrawerControl() async throws {
        for page in NativeStreamControlsPanel.Tab.allCases {
            let coordinator = makeDrawerCoordinator(onReopen: {})
            coordinator.setFingerMouseEnabled(true)
            let navigator = NativeStreamControllerHUDNavigator()
            let (window, host) = try await hostDrawer(coordinator, size: .large, page: page, navigator: navigator)
            defer { window.isHidden = true; window.rootViewController = nil }
            if page == .stream {
                // Show Reset and Apply too.
                try XCTUnwrap(drawerElement("Max bitrate", in: host)).accessibilityIncrement()
                try await Task.sleep(nanoseconds: 400_000_000)
                XCTAssertNotNil(drawerElement("Apply", in: host))
            }
            let frames = navigator.focusableFrames
            let controls = accessibilityElements(in: host.view).filter { element in
                let traits = element.accessibilityTraits
                return (traits.contains(.button) || traits.contains(.adjustable)) && !traits.contains(.notEnabled)
            }
            XCTAssertGreaterThan(controls.count, 3, "\(page)")
            for control in controls {
                let frame = control.accessibilityFrame
                let centre = CGPoint(x: frame.midX, y: frame.midY)
                XCTAssertTrue(frames.contains { $0.insetBy(dx: -0.5, dy: -0.5).contains(centre) },
                              "\(page): \(control.accessibilityLabel ?? "?") at \(frame) has no controller focus")
            }
        }
    }

    /// A drawer switch is one VoiceOver stop, named by its title, read with its state and
    /// toggled by activating it.
    @MainActor
    func testDrawerToggleRowIsOneAccessibleSwitch() async throws {
        let coordinator = makeDrawerCoordinator()
        let (window, host) = try await hostDrawer(coordinator, size: .large, page: .stats)
        defer { window.isHidden = true; window.rootViewController = nil }
        let before = coordinator.showStatsOverlay
        let matches = accessibilityElements(in: host.view).filter { $0.accessibilityLabel == "Stream stats" }
        XCTAssertEqual(matches.count, 1, "the title is not read again as loose text")
        let row = try XCTUnwrap(matches.first)
        XCTAssertEqual(row.accessibilityValue, before ? "Shown" : "Hidden")
        XCTAssertGreaterThanOrEqual(row.accessibilityFrame.height, 48 - 0.5)
        XCTAssertFalse(accessibilityElements(in: host.view).contains { $0.accessibilityLabel == (before ? "Shown" : "Hidden") },
                       "the state is the switch's value, not a separate element")
        XCTAssertTrue(row.accessibilityActivate())
        try await Task.sleep(nanoseconds: 300_000_000)
        XCTAssertEqual(coordinator.showStatsOverlay, !before)
    }
}

// MARK: - Queue and loading

extension OpenNOWiOSParityTests {
    private static func makeQueueSession(status: Int, position: Int?, seatSetupStep: Int?,
                                         gpuType: String? = nil, zone: String = "NP-DAL-01") -> ActiveSession {
        ActiveSession(
            id: "queue", game: makeGame(title: "Queue", controls: []), startedAt: Date(timeIntervalSince1970: 1_000_000),
            status: status,
            queuePosition: position, seatSetupStep: seatSetupStep, serverIp: nil, mediaIp: nil, mediaPort: 0,
            signalingServer: nil, signalingUrl: nil, iceServers: [], zone: zone,
            streamingBaseUrl: "https://example.invalid", clientId: "client", deviceId: "device", adState: nil,
            gpuType: gpuType)
    }

    func testQueueStepsFromSessionState() {
        XCTAssertEqual(QueueLaunchStep.current(for: nil), .requested, "no session yet: the request is in flight")
        // Status 1 is the queue, including seat setup step 1 and a position.
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 1, position: 12, seatSetupStep: 1)),
                       .waitingForRig)
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 1, position: nil, seatSetupStep: nil)),
                       .waitingForRig)
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 1, position: 1, seatSetupStep: 1)),
                       .waitingForRig)
        // Past the queue, the seat setup step says the rig is being set up.
        for step in 3...5 {
            XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 1, position: 0, seatSetupStep: step)),
                           .settingUpRig, "seat setup step \(step)")
        }
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 2, position: nil, seatSetupStep: 4)),
                       .settingUpRig)
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 2, position: nil, seatSetupStep: nil)),
                       .settingUpRig)
        XCTAssertEqual(QueueLaunchStep.current(for: Self.makeQueueSession(status: 3, position: nil, seatSetupStep: nil)),
                       .connecting)

        // Desktop's wording, which turns into the outcome once a step is done.
        XCTAssertEqual(QueueLaunchStep.allCases.map { $0.label(isDone: false) },
                       ["Session requested", "Waiting for a rig", "Setting up the rig", "Connecting the stream"])
        XCTAssertEqual(QueueLaunchStep.waitingForRig.label(isDone: true), "Got a rig")
        XCTAssertEqual(QueueLaunchStep.settingUpRig.label(isDone: true), "Rig is set up")
    }

    func testQueueRigRowsShowOnlyReportedValues() {
        let settings = AppSettings.default
        XCTAssertEqual(QueueRigRow.rows(for: nil, settings: settings, membershipTier: nil), [])

        let withoutGPU = QueueRigRow.rows(
            for: Self.makeQueueSession(status: 1, position: 3, seatSetupStep: 1), settings: settings, membershipTier: nil)
        XCTAssertEqual(withoutGPU.map(\.label), ["Zone", "Requested"], "no GPU row without a reported GPU")
        XCTAssertEqual(withoutGPU.first?.value, "NP-DAL-01")
        let requested = GameDetailsLaunchRequests(settings: settings, membershipTier: nil, regions: []).picture
        XCTAssertEqual(withoutGPU.last?.value, requested)

        let withGPU = QueueRigRow.rows(
            for: Self.makeQueueSession(status: 2, position: nil, seatSetupStep: 4, gpuType: "RTX 4080", zone: " "),
            settings: settings, membershipTier: nil)
        XCTAssertEqual(withGPU.map(\.label), ["GPU", "Requested"], "an empty zone is hidden, never invented")
        XCTAssertEqual(withGPU.first?.value, "RTX 4080")
    }

    func testQueueWaitedClockMatchesDesktop() {
        XCTAssertEqual(QueueWaitedText.clock(0), "00:00")
        XCTAssertEqual(QueueWaitedText.clock(65), "01:05")
        XCTAssertEqual(QueueWaitedText.clock(3_599), "59:59")
        XCTAssertEqual(QueueWaitedText.clock(3_725), "1:02:05")
        XCTAssertEqual(QueueWaitedText.clock(-4), "00:00")
        let start = Date(timeIntervalSinceReferenceDate: 1_000)
        XCTAssertEqual(QueueWaitedText.seconds(since: start, now: start.addingTimeInterval(90.9)), 90)
        XCTAssertEqual(QueueWaitedText.seconds(since: start, now: start.addingTimeInterval(-5)), 0)
    }

    @MainActor
    func testQueueCancelAlwaysConfirms() async throws {
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 12)
        let view = StreamLoadingView(coversBottomBar: true).environmentObject(store).openNowTheme(store.settings)
        let (window, host) = try hostInWindow(view)
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 400_000_000)

        func element(_ label: String) -> NSObject? {
            accessibilityElements(in: host.view).first { $0.accessibilityLabel == label }
        }
        var labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        for label in ["Session requested", "Waiting for a rig", "Queue position 12"] {
            XCTAssertTrue(labels.contains(label), "\(label) missing: \(labels)")
        }

        // Cancel only asks, with desktop's queue copy, and ends nothing.
        XCTAssertTrue(try XCTUnwrap(element("Cancel")).accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        XCTAssertTrue(labels.contains("End this cloud session?"), "\(labels)")
        XCTAssertTrue(labels.contains("Your session request will be cancelled and you will leave the queue."))
        XCTAssertFalse(labels.contains("Minimize"), "the queue is hidden from VoiceOver behind the card: \(labels)")
        XCTAssertEqual(store.activeSession?.id, "debug-queue-preview")

        let keepWaiting = try XCTUnwrap(element("Keep waiting"))
        let end = try XCTUnwrap(element("End session"))
        XCTAssertEqual(keepWaiting.accessibilityFrame.height, end.accessibilityFrame.height, accuracy: 0.5,
                       "desktop's two buttons are one height")
        XCTAssertGreaterThanOrEqual(end.accessibilityFrame.height, 44)
        // A phone in portrait is too narrow for the row: stacked, both span the card's width.
        let keepFrame = keepWaiting.accessibilityFrame, endFrame = end.accessibilityFrame
        XCTAssertGreaterThan(endFrame.minY, keepFrame.maxY - 0.5, "stacked at 393 pt: \(keepFrame) vs \(endFrame)")
        XCTAssertEqual(keepFrame.width, endFrame.width, accuracy: 0.5, "stacked buttons are one width")
        XCTAssertEqual(keepFrame.minX, endFrame.minX, accuracy: 0.5, "stacked buttons line up")
        XCTAssertGreaterThan(endFrame.width, 393 / 2, "stacked buttons fill the card: \(endFrame)")

        // Keep waiting closes the card and leaves the session alone.
        XCTAssertTrue(keepWaiting.accessibilityActivate())
        try await Task.sleep(nanoseconds: 400_000_000)
        labels = accessibilityElements(in: host.view).compactMap(\.accessibilityLabel)
        XCTAssertFalse(labels.contains("End this cloud session?"), "\(labels)")
        XCTAssertTrue(labels.contains("Minimize"))
        XCTAssertEqual(store.activeSession?.id, "debug-queue-preview")
    }

    @MainActor
    func testEndSessionConfirmationButtonsShareOneHeight() async throws {
        for size in [DynamicTypeSize.large, .accessibility3] {
            let coordinator = makeDrawerCoordinator()
            let (window, host) = try await hostDrawer(coordinator, size: size)
            defer { window.isHidden = true; window.rootViewController = nil }
            XCTAssertTrue(try XCTUnwrap(drawerElement("End session…", in: host)).accessibilityActivate())
            try await Task.sleep(nanoseconds: 400_000_000)
            let keep = try XCTUnwrap(drawerElement("Keep playing", in: host)).accessibilityFrame
            let end = try XCTUnwrap(drawerElement("End session", in: host)).accessibilityFrame
            XCTAssertEqual(keep.height, end.height, accuracy: 0.5, "at \(size): \(keep) vs \(end)")
            XCTAssertGreaterThanOrEqual(end.height, 48 - 0.5, "at \(size)")
        }
    }
}

// MARK: - Redesign step 4c: sign-in and onboarding

extension OpenNOWiOSParityTests {
    @MainActor
    private func loginLabels(sizeClass: UserInterfaceSizeClass, state: String) async throws
        -> (labels: [String], buttons: [(label: String, frame: CGRect)]) {
        let store = OpenNOWStore()
        store.installDebugLoginPreview(state)
        let view = LoginView()
            .environmentObject(store)
            .openNowTheme(store.settings)
            .environment(\.horizontalSizeClass, sizeClass)
        let size = sizeClass == .regular ? CGSize(width: 1_032, height: 1_376) : CGSize(width: 393, height: 852)
        let (window, host) = try hostInWindow(view, size: size)
        defer { window.isHidden = true; window.rootViewController = nil }
        try await Task.sleep(nanoseconds: 400_000_000)
        host.view.layoutIfNeeded()
        let elements = accessibilityElements(in: host.view)
        // Frames are read here, while the window is still on screen.
        return (elements.compactMap(\.accessibilityLabel),
                elements.filter { $0.accessibilityTraits.contains(.button) }
                    .map { ($0.accessibilityLabel ?? "", $0.accessibilityFrame) })
    }

    /// §12 step 4c: code sign-in offers the QR code only on regular width; compact width offers
    /// "Sign in on another device" and shows the code without a QR image.
    @MainActor
    func testLoginOffersQRCodeOnlyOnRegularWidth() async throws {
        func has(_ labels: [String], _ text: String) -> Bool { labels.contains { $0.contains(text) } }

        let compact = try await loginLabels(sizeClass: .compact, state: "")
        XCTAssertTrue(has(compact.labels, "Sign in with NVIDIA"), "\(compact.labels)")
        XCTAssertTrue(has(compact.labels, "Sign in on another device"), "\(compact.labels)")
        XCTAssertFalse(has(compact.labels, "QR code"), "\(compact.labels)")

        let regular = try await loginLabels(sizeClass: .regular, state: "")
        XCTAssertTrue(has(regular.labels, "Sign in with a QR code"), "\(regular.labels)")
        XCTAssertFalse(has(regular.labels, "Sign in on another device"), "\(regular.labels)")

        let compactCode = try await loginLabels(sizeClass: .compact, state: "code")
        XCTAssertFalse(has(compactCode.labels, "QR code for NVIDIA sign-in"), "\(compactCode.labels)")
        XCTAssertTrue(has(compactCode.labels, "login.nvidia.com/device"), "the address to type is shown")

        let regularCode = try await loginLabels(sizeClass: .regular, state: "code")
        XCTAssertTrue(has(regularCode.labels, "QR code for NVIDIA sign-in"), "\(regularCode.labels)")

        for result in [compact, regular, compactCode, regularCode] {
            XCTAssertFalse(result.buttons.isEmpty)
            for button in result.buttons {
                XCTAssertGreaterThanOrEqual(button.frame.height, 44 - 0.5, button.label)
            }
        }
    }

    /// §12 step 4c: onboarding keeps its six steps and copy, with Skip setup in the header and
    /// a Back / Continue footer whose targets are at least 44 pt.
    @MainActor
    func testOnboardingStepsKeepCopyWithBackContinueFooter() async throws {
        let store = OpenNOWStore()
        let view = IntroSetupView(onFinish: {})
            .environmentObject(store)
            .openNowTheme(store.settings)
        let (window, host) = try hostInWindow(view)
        defer { window.isHidden = true; window.rootViewController = nil }

        let steps = ["Welcome to OpenNOW", "Make it yours", "Choose your stream", "Play your way",
                     "Ready when you are", "Your GeForce NOW account"]
        for (index, title) in steps.enumerated() {
            try await Task.sleep(nanoseconds: 450_000_000)
            host.view.layoutIfNeeded()
            let elements = accessibilityElements(in: host.view)
            let labels = elements.compactMap(\.accessibilityLabel)
            XCTAssertTrue(labels.contains(title), "\(title) missing from \(labels)")
            XCTAssertTrue(labels.contains("Step \(index + 1) of 6"), "\(labels)")
            XCTAssertEqual(labels.contains("Back"), index > 0, "Back on step \(index + 1)")
            XCTAssertEqual(labels.contains("Skip setup"), index < 5, "Skip setup on step \(index + 1)")
            let forward = index == 0 ? "Get Started" : index == 5 ? "Open Store" : "Continue"
            let next = try XCTUnwrap(elements.first { $0.accessibilityLabel == forward }, "\(labels)")
            for button in elements where button.accessibilityTraits.contains(.button)
                && ["Back", "Skip setup", forward].contains(button.accessibilityLabel ?? "") {
                XCTAssertGreaterThanOrEqual(button.accessibilityFrame.height, 44 - 0.5, button.accessibilityLabel ?? "")
                XCTAssertGreaterThanOrEqual(button.accessibilityFrame.width, 44 - 0.5, button.accessibilityLabel ?? "")
            }
            if index < 5 { XCTAssertTrue(next.accessibilityActivate()) }
        }
    }
}
