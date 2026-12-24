import XCTest
@testable import OpenNOWiOS

/// Per-game stream settings: a game's own resolution, frame rate and bitrate over the global
/// stream settings, how they reach a launch or a resume, in-stream changes, resets, and the
/// touch and console choices that edit them.
@MainActor
final class GameStreamOverrideTests: XCTestCase {
    /// Everything the store reads at start and writes while these tests run.
    private static let keys = ["OpenNOW.iOS.settings", "OpenNOW.iOS.activeSession",
                               "OpenNOW.iOS.activeStreamSettings", "OpenNOW.iOS.activeStreamBitrateIsSessionOnly"]
    private var saved: [Any?] = []

    override func setUp() {
        super.setUp()
        saved = Self.keys.map { UserDefaults.standard.object(forKey: $0) }
        Self.keys.forEach { UserDefaults.standard.removeObject(forKey: $0) }
    }

    override func tearDown() {
        for (key, value) in zip(Self.keys, saved) {
            if let value { UserDefaults.standard.set(value, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
        }
        super.tearDown()
    }

    private var game: CloudGame { OpenNOWStore.debugStorePreviewGames[0] }
    private var otherGame: CloudGame { OpenNOWStore.debugStorePreviewGames[1] }

    private func previewStore() -> OpenNOWStore {
        let store = OpenNOWStore()
        store.installDebugLibraryPreview() // a Free account
        return store
    }

    // MARK: Model

    func testSettingsSavedBeforePerGameSettingsDecodeUnchanged() throws {
        var stored = AppSettings.default
        stored.preferredFPS = 30
        stored.maxBitrateMbps = 40
        stored.preferredResolution = "1920x1080"
        stored.normalizeStreamDefaults() // as every load does
        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(stored)) as? [String: Any])
        json.removeValue(forKey: "gameStreamOverrides")
        let legacy = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(legacy.gameStreamOverrides, [:])
        XCTAssertEqual(legacy, stored)

        // An unreadable map loses only the per-game settings.
        json["gameStreamOverrides"] = "not a map"
        let damaged = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(damaged.gameStreamOverrides, [:])
        XCTAssertEqual(damaged.maxBitrateMbps, 40)
    }

    func testPerGameSettingsRoundTripAndKeepOnlyValidValues() throws {
        var settings = AppSettings.default
        XCTAssertTrue(settings.setGameStreamOverride(
            GameStreamOverride(aspectRatio: "21:9", resolution: "2560x1080", fps: 120, maxBitrateMbps: 0), forGameKey: "a"))
        XCTAssertTrue(settings.setGameStreamOverride(GameStreamOverride(fps: 30), forGameKey: "b"))
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONEncoder().encode(settings))
        XCTAssertEqual(decoded.gameStreamOverrides, settings.gameStreamOverrides)
        XCTAssertEqual(decoded.gameStreamOverrides["a"]?.maxBitrateMbps, 0, "Auto is a choice, not unset")

        // Half a resolution choice, an unknown aspect, a frame rate no plan offers: dropped.
        // A bitrate between presets goes to the nearest, as the global one does.
        let sanitized = GameStreamOverride(aspectRatio: "16:9", resolution: nil, fps: 45, maxBitrateMbps: 33).sanitized()
        XCTAssertEqual(sanitized, GameStreamOverride(maxBitrateMbps: 35))
        XCTAssertNil(GameStreamOverride(aspectRatio: "3:1", resolution: "Auto").sanitized().aspectRatio)
        XCTAssertEqual(GameStreamOverride(aspectRatio: "16:9", resolution: "1280x800").sanitized().resolution, "1280x720",
                       "normalized against its aspect ratio, as the global resolution is")

        // Nothing left: the game's entry goes.
        XCTAssertTrue(settings.setGameStreamOverride(GameStreamOverride(fps: 45), forGameKey: "b"))
        XCTAssertNil(settings.gameStreamOverrides["b"])
        XCTAssertFalse(settings.setGameStreamOverride(GameStreamOverride(fps: 30), forGameKey: ""))
    }

    func testTheNumberOfGamesIsBounded() throws {
        var settings = AppSettings.default
        for index in 0..<GameStreamOverride.maxGames {
            XCTAssertTrue(settings.setGameStreamOverride(GameStreamOverride(fps: 30), forGameKey: "game-\(index)"))
        }
        XCTAssertFalse(settings.setGameStreamOverride(GameStreamOverride(fps: 30), forGameKey: "one-more"))
        XCTAssertTrue(settings.setGameStreamOverride(GameStreamOverride(fps: 60), forGameKey: "game-0"),
                      "an existing game can still change")

        var json = try XCTUnwrap(JSONSerialization.jsonObject(with: JSONEncoder().encode(settings)) as? [String: Any])
        var map = try XCTUnwrap(json["gameStreamOverrides"] as? [String: Any])
        map["zz-extra"] = ["fps": 30]
        json["gameStreamOverrides"] = map
        let decoded = try JSONDecoder().decode(AppSettings.self, from: JSONSerialization.data(withJSONObject: json))
        XCTAssertEqual(decoded.gameStreamOverrides.count, GameStreamOverride.maxGames)
    }

    // MARK: Merge

    func testUnsetFieldsFollowTheGlobalSettings() {
        var global = AppSettings.default
        global.streamPreset = .high
        global.preferredAspectRatio = "16:10"
        global.preferredResolution = "1920x1200"
        global.preferredFPS = 60
        global.maxBitrateMbps = 0
        global.preferredQuality = "Quality"
        global.preferredCodec = "H265"
        XCTAssertEqual(global.applyingGameStreamOverride(forGameKey: "game"), global, "no entry: unchanged")
        XCTAssertEqual(global.applyingGameStreamOverride(forGameKey: nil), global)

        global.gameStreamOverrides["game"] = GameStreamOverride(fps: 30)
        let merged = global.applyingGameStreamOverride(forGameKey: "game")
        XCTAssertEqual(merged.preferredFPS, 30)
        XCTAssertEqual(merged.preferredAspectRatio, "16:10")
        XCTAssertEqual(merged.preferredResolution, "1920x1200")
        XCTAssertEqual(merged.maxBitrateMbps, 0)
        XCTAssertEqual(merged.preferredQuality, "Quality", "Auto bitrate still uses the global Quality")
        XCTAssertEqual(merged.preferredCodec, "H265")
        XCTAssertEqual(merged.streamPreset, .custom)

        global.gameStreamOverrides["game"] = GameStreamOverride(aspectRatio: "21:9", resolution: "2560x1080", maxBitrateMbps: 50)
        let resolution = global.applyingGameStreamOverride(forGameKey: "game")
        XCTAssertEqual(resolution.preferredAspectRatio, "21:9")
        XCTAssertEqual(resolution.preferredResolution, "2560x1080")
        XCTAssertEqual(resolution.preferredFPS, 60)
        XCTAssertEqual(resolution.maxBitrateMbps, 50)
    }

    func testLaunchUsesTheGamesSettingsAndALinkWinsOverThem() {
        let store = previewStore()
        store.settings.preferredFPS = 60
        store.settings.maxBitrateMbps = 20
        store.setGameStreamOverride(GameStreamOverride(aspectRatio: "16:9", resolution: "1920x1080",
                                                       fps: 30, maxBitrateMbps: 50), for: game)

        let launch = store.launchStreamSettings(for: game)
        XCTAssertEqual(launch.preferredResolution, "1920x1080")
        XCTAssertEqual(launch.preferredFPS, 30)
        XCTAssertEqual(launch.maxBitrateMbps, 50)
        let profile = StreamSettingsResolver.profile(for: launch, membershipTier: "FREE")
        XCTAssertEqual(profile.fps, 30)
        XCTAssertEqual(profile.maxBitrateKbps, 50_000)

        let other = store.launchStreamSettings(for: otherGame)
        XCTAssertEqual(other.preferredFPS, 60)
        XCTAssertEqual(other.maxBitrateMbps, 20)

        let link = DeepLinkStreamOverride(query: ["resolution": "2560x1440", "fps": "60"])
        let linked = store.launchStreamSettings(for: game, streamOverride: link)
        XCTAssertEqual(linked.preferredResolution, "2560x1440")
        XCTAssertEqual(linked.preferredFPS, 60)
        XCTAssertEqual(linked.maxBitrateMbps, 50, "what the link leaves out comes from the game")
        XCTAssertNil(DeepLinkStreamOverride(query: ["fps": "20"]))

        // The plan still caps what the game asks for.
        var ultimate = store.settings
        ultimate.gameStreamOverrides[catalogStableGameKey(game)] = GameStreamOverride(
            aspectRatio: "16:9", resolution: "3840x2160", fps: 120)
        let capped = StreamSettingsResolver.profile(
            for: ultimate.applyingGameStreamOverride(forGameKey: catalogStableGameKey(game)), membershipTier: "FREE")
        XCTAssertEqual(capped.fps, 60)
        XCTAssertLessThanOrEqual(capped.height, 1200)
    }

    func testSavingIsLimitedToWhatThePlanOffers() {
        let store = previewStore()
        store.setGameStreamOverride(GameStreamOverride(aspectRatio: "16:9", resolution: "3840x2160",
                                                       fps: 120, maxBitrateMbps: 75), for: game)
        let saved = store.gameStreamOverride(for: game)
        XCTAssertNil(saved?.fps, "Free offers 30 and 60")
        XCTAssertEqual(saved?.resolution, "Auto", "Free cannot request 4K")
        XCTAssertEqual(saved?.maxBitrateMbps, 75)
        XCTAssertTrue(store.hasGameStreamOverride(for: game))
        XCTAssertEqual(store.streamSettings(for: game).maxBitrateMbps, 75)

        store.resetGameStreamOverride(for: game)
        XCTAssertFalse(store.hasGameStreamOverride(for: game))
        XCTAssertEqual(OpenNOWStore().settings.gameStreamOverrides, [:], "the reset was saved")
    }

    func testChangingOneFieldKeepsAnotherThePlanNoLongerOffers() {
        let store = previewStore() // Free: 30 and 60 FPS, no 4K
        // Saved while the account was Ultimate.
        store.settings.gameStreamOverrides[catalogStableGameKey(game)] = GameStreamOverride(
            aspectRatio: "16:9", resolution: "3840x2160", fps: 120)

        var changed = store.gameStreamOverride(for: game)!
        changed.maxBitrateMbps = 50
        store.setGameStreamOverride(changed, for: game)
        XCTAssertEqual(store.gameStreamOverride(for: game),
                       GameStreamOverride(aspectRatio: "16:9", resolution: "3840x2160", fps: 120, maxBitrateMbps: 50),
                       "only the changed field is checked against the plan; a launch caps the rest")

        changed.fps = 90
        store.setGameStreamOverride(changed, for: game)
        XCTAssertNil(store.gameStreamOverride(for: game)?.fps, "a newly chosen frame rate is still checked")
        XCTAssertEqual(store.gameStreamOverride(for: game)?.resolution, "3840x2160")
    }

    // MARK: Resume

    func testResumeUsesTheGamesSettingsOnlyForAnExactMatch() {
        let store = previewStore()
        store.settings.maxBitrateMbps = 20
        store.setGameStreamOverride(GameStreamOverride(maxBitrateMbps: 50), for: game)
        let exact = RemoteSessionCandidate(id: "exact", appId: game.launchAppId, status: 2, serverIp: nil,
                                           streamSettingsSignature: nil, resolution: nil, fps: nil)
        XCTAssertEqual(store.resumeStreamSettings(for: exact).maxBitrateMbps, 50)

        // An unknown app ID falls back to the first game for display; its settings must not apply.
        let unknown = RemoteSessionCandidate(id: "unknown", appId: "999999", status: 2, serverIp: nil,
                                             streamSettingsSignature: nil, resolution: nil, fps: nil)
        XCTAssertEqual(store.gameForRemoteSession(unknown).map(catalogStableGameKey), catalogStableGameKey(game))
        XCTAssertEqual(store.resumeStreamSettings(for: unknown).maxBitrateMbps, 20)
    }

    // MARK: In-stream changes

    func testInStreamBitrateChangeForAGameWithItsOwnBitrateIsForThatStreamOnly() {
        let store = previewStore()
        store.settings.maxBitrateMbps = 20
        store.settings.preferredCodec = "H264"
        store.setGameStreamOverride(GameStreamOverride(maxBitrateMbps: 50), for: game)
        store.installDebugActiveStream(for: game)
        XCTAssertEqual(store.currentStreamerSettings.maxBitrateMbps, 50)

        var live = store.currentStreamerSettings
        live.maxBitrateMbps = 75
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.currentStreamerSettings.maxBitrateMbps, 75, "this stream uses it")
        XCTAssertEqual(store.settings.maxBitrateMbps, 20, "never saved to Settings")
        XCTAssertEqual(store.gameStreamOverride(for: game)?.maxBitrateMbps, 50, "nor to the game's own")
        XCTAssertEqual(store.settings.preferredCodec, "H264")

        // The stream never settled: the session goes back, Settings stay as they were.
        store.rollBackUnconfirmedInStreamQualityChange()
        XCTAssertEqual(store.currentStreamerSettings.maxBitrateMbps, 50)
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)
        XCTAssertEqual(store.settings.preferredCodec, "H264")

        // Codec is not per game: an in-stream codec change is still saved.
        live = store.currentStreamerSettings
        live.maxBitrateMbps = 60
        live.preferredCodec = "AV1"
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.settings.preferredCodec, "AV1")
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)
        store.rollBackUnconfirmedInStreamQualityChange()
        XCTAssertEqual(store.settings.preferredCodec, "H264")
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)

        // A game without its own bitrate keeps saving in-stream bitrate changes.
        store.installDebugActiveStream(for: otherGame)
        live = store.currentStreamerSettings
        live.maxBitrateMbps = 40
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.settings.maxBitrateMbps, 40)
        store.confirmInStreamQualityChange()
    }

    func testResettingTheGameMidStreamNeverSavesItsBitrate() {
        let store = previewStore()
        store.settings.maxBitrateMbps = 20
        store.settings.preferredCodec = "H264"
        store.setGameStreamOverride(GameStreamOverride(maxBitrateMbps: 50), for: game)
        store.installDebugActiveStream(for: game)

        // The game goes back to the global settings while its session keeps running.
        store.resetGameStreamOverride(for: game)
        var live = store.currentStreamerSettings
        XCTAssertEqual(live.maxBitrateMbps, 50, "the session keeps what it launched with")
        live.preferredCodec = "AV1"
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.settings.preferredCodec, "AV1")
        XCTAssertEqual(store.settings.maxBitrateMbps, 20, "a codec change does not carry the session's bitrate")
        store.rollBackUnconfirmedInStreamQualityChange()
        XCTAssertEqual(store.settings.preferredCodec, "H264")
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)

        live = store.currentStreamerSettings
        live.maxBitrateMbps = 75
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.settings.maxBitrateMbps, 20, "still the launch's rule: this session only")
        XCTAssertEqual(store.currentStreamerSettings.maxBitrateMbps, 75)
    }

    func testASessionRestoredAtLaunchKeepsItsBitrateForThatSession() throws {
        var stored = AppSettings.default
        stored.maxBitrateMbps = 20
        stored.queueLiveActivitiesEnabled = false
        var streamSettings = stored
        streamSettings.maxBitrateMbps = 50
        let session = ActiveSession(
            id: "restored-session", game: game, startedAt: Date(), status: 1, queuePosition: 4,
            seatSetupStep: 1, serverIp: nil, mediaIp: nil, mediaPort: 0, signalingServer: nil,
            signalingUrl: nil, iceServers: [], zone: "NP-DAL-01", streamingBaseUrl: "https://preview.invalid",
            clientId: "test", deviceId: "test", adState: nil)
        let defaults = UserDefaults.standard
        defaults.set(try JSONEncoder().encode(stored), forKey: "OpenNOW.iOS.settings")
        defaults.set(try JSONEncoder().encode(session), forKey: "OpenNOW.iOS.activeSession")
        defaults.set(try JSONEncoder().encode(streamSettings), forKey: "OpenNOW.iOS.activeStreamSettings")
        defaults.set(true, forKey: "OpenNOW.iOS.activeStreamBitrateIsSessionOnly")

        let store = OpenNOWStore()
        XCTAssertTrue(store.activeStreamBitrateIsSessionOnly)
        XCTAssertTrue(defaults.bool(forKey: "OpenNOW.iOS.activeStreamBitrateIsSessionOnly"), "kept with the session")
        var live = store.currentStreamerSettings
        XCTAssertEqual(live.maxBitrateMbps, 50)
        live.maxBitrateMbps = 75
        store.applyStreamerSettings(live)
        XCTAssertEqual(store.currentStreamerSettings.maxBitrateMbps, 75)
        XCTAssertEqual(store.settings.maxBitrateMbps, 20)

        // An older snapshot without the flag keeps today's rule: the change is saved.
        defaults.removeObject(forKey: "OpenNOW.iOS.activeStreamBitrateIsSessionOnly")
        defaults.set(try JSONEncoder().encode(streamSettings), forKey: "OpenNOW.iOS.activeStreamSettings")
        XCTAssertFalse(OpenNOWStore().activeStreamBitrateIsSessionOnly)
    }

    // MARK: Reset

    func testResetSettingsKeepsOrClearsGamesOwnSettings() {
        let store = previewStore()
        store.settings.preferredFPS = 30
        store.setGameStreamOverride(GameStreamOverride(maxBitrateMbps: 50), for: game)

        store.resetSettings(includingGameStreamOverrides: false)
        XCTAssertEqual(store.settings.preferredFPS, AppSettings.default.preferredFPS)
        XCTAssertEqual(store.gameStreamOverride(for: game)?.maxBitrateMbps, 50)

        store.resetSettings(includingGameStreamOverrides: true)
        XCTAssertEqual(store.settings.gameStreamOverrides, [:])
        XCTAssertEqual(OpenNOWStore().settings.gameStreamOverrides, [:], "the reset was saved")
    }

    func testConsoleResetConfirmationRunsTheChosenAction() {
        let model = ConsoleSettingsModel()
        var globalOnly = 0
        var everything = 0
        let confirmation = ConsoleSettingsModel.Confirmation(
            title: "Reset settings?", actionTitle: "Reset Global Settings Only", action: { globalOnly += 1 },
            secondaryActionTitle: "Reset Global and Per-Game Settings", secondaryAction: { everything += 1 })
        model.presentConfirmation(confirmation)
        model.confirm(secondary: true)
        XCTAssertEqual(everything, 1)
        XCTAssertEqual(globalOnly, 0)
        XCTAssertNil(model.sheet)

        model.presentConfirmation(confirmation)
        model.confirm()
        XCTAssertEqual(globalOnly, 1)
        XCTAssertEqual(everything, 1)
    }

    // MARK: Choices

    func testChoicesStartWithTheGlobalValueAndSetResolutionWithItsAspect() {
        var global = AppSettings.default
        global.preferredAspectRatio = "16:9"
        global.preferredResolution = "1920x1080"
        global.maxBitrateMbps = 0

        let bitrate = GameStreamSettingsField.maxBitrate.choices(override: nil, global: global, membershipTier: "FREE")
        XCTAssertTrue(bitrate[0].isDefault)
        XCTAssertEqual(bitrate[0].label, "Auto")
        XCTAssertTrue(bitrate[0].isCurrent)
        XCTAssertEqual(bitrate.dropFirst().map(\.label).first, "Auto", "Auto can also be the game's own")

        let frameRates = GameStreamSettingsField.frameRate.choices(override: nil, global: global, membershipTier: "FREE")
        XCTAssertEqual(frameRates.dropFirst().map(\.id), ["30", "60"])

        let aspects = GameStreamSettingsField.aspectRatio.choices(override: nil, global: global, membershipTier: "FREE")
        let wide = aspects.first { $0.id == "21:9" }
        XCTAssertEqual(wide?.result.aspectRatio, "21:9")
        XCTAssertEqual(wide?.result.resolution, "Auto", "1920x1080 is not a 21:9 resolution")

        let resolutions = GameStreamSettingsField.resolution.choices(override: nil, global: global, membershipTier: "FREE")
        let hd = resolutions.first { $0.id == "1280x720" }
        XCTAssertEqual(hd?.result, GameStreamOverride(aspectRatio: "16:9", resolution: "1280x720"))
        XCTAssertEqual(resolutions.first { $0.id == "3840x2160" }?.isEnabled, false)

        let override = GameStreamOverride(aspectRatio: "16:9", resolution: "1280x720", fps: 30)
        let current = GameStreamSettingsField.resolution.choices(override: override, global: global, membershipTier: "FREE")
        XCTAssertEqual(current.first(where: \.isCurrent)?.id, "1280x720")
        XCTAssertEqual(current[0].result, GameStreamOverride(fps: 30), "Default clears aspect and resolution together")
    }

    // MARK: Console

    func testConsoleStreamSettingsSheetChoosesGoesBackAndResets() {
        let store = previewStore()
        let details = ConsoleDetailsModel()
        let navigator = ConsoleFocusNavigator()
        details.show(game, from: .home, store: store)

        details.openStreamSettings(navigator: navigator)
        XCTAssertEqual(details.sheet, .streamSettings)
        details.openStreamSetting(.frameRate, store: store, navigator: navigator)
        XCTAssertEqual(details.sheet, .streamSetting(.frameRate))
        XCTAssertTrue(details.back(navigator: navigator))
        XCTAssertEqual(details.sheet, .streamSettings)
        XCTAssertFalse(details.back(navigator: navigator), "the top level closes")

        details.openStreamSetting(.frameRate, store: store, navigator: navigator)
        let thirty = GameStreamSettingsField.frameRate.choices(
            override: store.gameStreamOverride(for: game), global: store.settings,
            membershipTier: store.streamMembershipTier).first { $0.id == "30" }!
        details.chooseStreamSetting(thirty, field: .frameRate, store: store, navigator: navigator)
        XCTAssertEqual(details.sheet, .streamSettings)
        XCTAssertEqual(store.gameStreamOverride(for: game)?.fps, 30)

        // Reset lives in Stream settings only; Library options does not repeat it.
        details.resetStreamSettings(store: store)
        XCTAssertNil(details.sheet)
        XCTAssertFalse(store.hasGameStreamOverride(for: game))
    }
}
