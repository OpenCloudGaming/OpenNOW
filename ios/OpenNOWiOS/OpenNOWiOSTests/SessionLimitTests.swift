import Foundation
import SwiftUI
import UIKit
import XCTest
@testable import OpenNOWiOS

final class SessionLimitTests: XCTestCase {
    func testSessionLimitTakesPrecedenceOverHTTPMembershipFallback() throws {
        let body = try JSONSerialization.data(withJSONObject: Self.refusal)
        let error = NSError(domain: "OpenNOW.Session", code: 403,
                            userInfo: [NSLocalizedDescriptionKey: String(decoding: body, as: UTF8.self)])
        let failure = OpenNOWFailure.classify(error, context: .launch)
        XCTAssertEqual(failure.kind, .sessionLimit)
        XCTAssertEqual(failure.recovery, .manageSessions)
        XCTAssertEqual(failure.code, "4AF1201A")
        XCTAssertFalse(failure.message.contains("membership"))
        XCTAssertEqual(failure.recovery.label, "Manage Sessions")
    }

    func testSessionLimitRecognizesProtocolStatusWithoutHTTP403() {
        for status: [String: Any] in [
            ["statusCode": 11],
            ["statusCode": "11"],
            ["unifiedErrorCode": 1_257_316_378],
            ["statusDescription": "SESSION_LIMIT_EXCEEDED_STATUS 4AF1201A"]
        ] {
            XCTAssertTrue(CloudMatchSessionLimitError.isSessionLimit(["requestStatus": status]))
        }
        XCTAssertFalse(CloudMatchSessionLimitError.isSessionLimit(["requestStatus": ["statusCode": 1]]))
        let failure = OpenNOWFailure.classify(CloudMatchSessionLimitError(sessions: [], code: nil), context: .launch)
        XCTAssertEqual(failure.kind, .sessionLimit)
        XCTAssertNil(failure.code)
    }

    func testForbiddenDoesNotInventAMembershipRequirement() {
        let generic = OpenNOWFailure.classify(NSError(domain: "OpenNOW.Session", code: 403), context: .launch)
        XCTAssertEqual(generic.kind, .rejected)
        XCTAssertEqual(generic.recovery, .reportProblem)
        let entitled = OpenNOWFailure.classify(NSError(domain: "OpenNOW.Session", code: 403,
            userInfo: [NSLocalizedDescriptionKey: #"{"requestStatus":{"statusDescription":"NOT_ENTITLED"}}"#]), context: .launch)
        XCTAssertEqual(entitled.kind, .notEntitled)
        XCTAssertEqual(entitled.recovery, .seePlans)
        XCTAssertEqual(OpenNOWFailure.classify(NSError(domain: "OpenNOW.Session", code: 401), context: .launch).kind, .authExpired)
    }

    func testAccountLibrarySyncPostsEmptyJSONWithIDTokenAndAccepts202() async throws {
        let client = Self.client(protocolClass: AccountLibrarySyncProtocol.self)
        let auth = Self.auth
        let tokens = AuthTokens(accessToken: auth.tokens.accessToken, refreshToken: nil, idToken: "fixture-id",
            expiresAt: auth.tokens.expiresAt, clientToken: nil, clientTokenExpiresAt: nil)
        let session = AuthSession(provider: auth.provider, tokens: tokens, user: auth.user)

        try await client.requestAccountLibrarySync(store: "  steam  ", session: session)
    }

    func testAccountLibrarySyncRejectsOtherSuccessStatusesAndUsesAccessTokenFallback() async throws {
        let client = Self.client(protocolClass: UnacceptedAccountLibrarySyncProtocol.self)

        do {
            try await client.requestAccountLibrarySync(store: "STEAM", session: Self.auth)
            XCTFail("Only HTTP 202 means the sync was accepted")
        } catch {
            XCTAssertEqual((error as NSError).code, 200)
        }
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

    func testCapturedQueuedSessionPreservesItsControlHostAndRequestSignature() throws {
        let candidate = try XCTUnwrap(GFNAPIClient.remoteSessionCandidates(in: [Self.queuedSession]).first)
        XCTAssertEqual(candidate.appId, "100013311")
        XCTAssertEqual(candidate.serverIp, "np-sof-02.cloudmatchbeta.nvidiagrid.net")
        XCTAssertEqual(candidate.sessionControlBaseUrl, "https://np-sof-02.cloudmatchbeta.nvidiagrid.net")
        XCTAssertEqual(candidate.resolution, "1920x1080")
        XCTAssertEqual(candidate.fps, 60)
        XCTAssertTrue(candidate.matchesStreamSettings(Self.settings, profile: Self.profile))
        let restored = try JSONDecoder().decode(RemoteSessionCandidate.self, from: JSONEncoder().encode(candidate))
        XCTAssertEqual(restored, candidate)
    }

    func testQueuedCompatibilityAllowsUnfinalizedMetadataButNotDifferentRequests() {
        let signature = StreamSettingsResolver.sessionSignature(for: Self.settings, profile: Self.profile)
        let queued = RemoteSessionCandidate(id: "queued", appId: "100013311", status: 1,
            serverIp: nil, streamSettingsSignature: signature, resolution: nil, fps: nil)
        XCTAssertTrue(queued.matchesStreamSettings(Self.settings, profile: Self.profile))
        let ready = RemoteSessionCandidate(id: "ready", appId: "100013311", status: 2,
            serverIp: nil, streamSettingsSignature: signature, resolution: nil, fps: nil)
        XCTAssertFalse(ready.matchesStreamSettings(Self.settings, profile: Self.profile))
        var changed = Self.settings
        changed.preferredCodec = "H264"
        XCTAssertFalse(queued.matchesStreamSettings(changed, profile: Self.profile))
        let downgraded = RemoteSessionCandidate(id: "ready", appId: "100013311", status: 2,
            serverIp: nil, streamSettingsSignature: signature, resolution: "1280x720", fps: 60)
        XCTAssertFalse(downgraded.matchesStreamSettings(Self.settings, profile: Self.profile))
    }

    @MainActor
    func testCreateRefusalRetainsOnlyTheExistingBlockingAllocation() async throws {
        let client = Self.client(protocolClass: SessionLimitRefusalProtocol.self)
        do {
            _ = try await client.startSession(session: Self.auth, game: OpenNOWStore.debugStorePreviewGames[0],
                vpcId: "NP-AMS-08", settings: Self.settings, streamProfile: Self.profile,
                streamingBaseUrl: "https://eu-netherlands-north.cloudmatchbeta.nvidiagrid.net",
                launchAppIdOverride: "100013311", deviceId: "fixture-device")
            XCTFail("The provider refused the second allocation")
        } catch let limit as CloudMatchSessionLimitError {
            XCTAssertEqual(limit.sessions.map(\.id), ["existing-queue"])
            XCTAssertEqual(limit.code, "4AF1201A")
            XCTAssertEqual(OpenNOWFailure.classify(limit, context: .launch).recovery, .manageSessions)
        }
    }

    @MainActor
    func testDLSSOverridesTravelInCloudMatchCreateOnly() async throws {
        let client = Self.client(protocolClass: DLSSSessionProtocol.self)
        let entitlements = try await client.fetchSubscription(session: Self.auth, vpcId: "NP-AMS-08")
        var settings = Self.settings
        settings.dlssOverrides.srModel = 13
        settings.dlssOverrides.srMode = DLSSOverrides.SuperResolutionMode.quality.rawValue
        settings.dlssOverrides.rrModel = 7
        settings.dlssOverrides.fgModel = 1
        settings.dlssOverrides.fgMode = 1
        settings.dlssOverrides.fgMultiplier = 4
        let game = OpenNOWStore.debugStorePreviewGames[0]
        let baseURL = Self.auth.provider.streamingServiceUrl
        let started = try await client.startSession(session: Self.auth, game: game,
            vpcId: "NP-AMS-08", settings: settings, streamProfile: Self.profile,
            streamingBaseUrl: baseURL, launchAppIdOverride: "100013311", deviceId: "fixture-device",
            dlssEntitlements: entitlements.dlssOverrideEntitlements)
        XCTAssertEqual(started.id, "dlss-create")

        let candidate = RemoteSessionCandidate(id: started.id, appId: "100013311", status: 2,
            serverIp: "192.0.2.1", streamSettingsSignature: nil, resolution: "1920x1080", fps: 60)
        let resumed = try await client.claimSession(session: Self.auth, candidate: candidate, game: game,
            streamingBaseUrl: baseURL, vpcId: "NP-AMS-08", settings: settings, deviceId: "fixture-device")
        XCTAssertEqual(resumed.id, started.id)
        XCTAssertEqual(resumed.gpuType, "Resume Fixture GPU")
    }

    @MainActor
    func testQueuedResumePollsTheExistingControlHostWithoutCreatingOrClaiming() async throws {
        let client = Self.client(protocolClass: SessionLimitQueueProtocol.self)
        let candidate = try XCTUnwrap(GFNAPIClient.remoteSessionCandidates(in: [Self.queuedSession]).first)
        let active = try await client.resumeQueuedSession(session: Self.auth, candidate: candidate,
            game: OpenNOWStore.debugStorePreviewGames[0],
            streamingBaseUrl: "https://eu-netherlands-north.cloudmatchbeta.nvidiagrid.net",
            vpcId: "NP-AMS-08", settings: Self.settings, deviceId: "fixture-device")
        XCTAssertEqual(active.id, "existing-queue")
        XCTAssertEqual(active.status, 1)
        XCTAssertEqual(active.queuePosition, 48)
        XCTAssertEqual(active.allocatedAppId, "100013311")
        XCTAssertEqual(SessionControlRouting.pollBase(for: active), "https://np-sof-02.cloudmatchbeta.nvidiagrid.net")
    }

    @MainActor
    func testManageSessionsRecoveryPresentsExistingQueueControls() async throws {
        let scene = try XCTUnwrap(UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first)
        let previousKeyWindow = scene.windows.first(where: \.isKeyWindow)
        let store = OpenNOWStore()
        store.installDebugQueuePreview(position: 48)
        store.queueOverlayVisible = false
        let host = UIHostingController(rootView: MainTabView(initialPage: .store).environmentObject(store))
        let window = UIWindow(windowScene: scene)
        window.rootViewController = host
        window.makeKeyAndVisible()
        defer {
            store.sessionManagementPresented = false
            if let id = store.activeSession?.id { store.handleEndedSession(id: id) }
            window.isHidden = true
            window.rootViewController = nil
            previousKeyWindow?.makeKeyAndVisible()
        }
        try await Task.sleep(nanoseconds: 300_000_000)
        store.performRecovery(.manageSessions)
        XCTAssertTrue(store.sessionManagementPresented)
        XCTAssertNil(store.pendingSettingsRoute)
        try await Task.sleep(nanoseconds: 700_000_000)
        XCTAssertNotNil(host.presentedViewController)
        window.layoutIfNeeded()
        let image = UIGraphicsImageRenderer(bounds: window.bounds).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
        let attachment = XCTAttachment(image: image)
        attachment.name = "Session-Limit-Recovery"
        attachment.lifetime = .keepAlways
        add(attachment)
        XCTAssertEqual(store.activeSession?.queuePosition, 48)
    }

    private static func client(protocolClass: AnyClass) -> GFNAPIClient {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.protocolClasses = [protocolClass]
        return GFNAPIClient(session: URLSession(configuration: configuration))
    }

    static var settings: AppSettings {
        var settings = AppSettings.default
        settings.streamPreset = .custom
        settings.preferredResolution = "1920x1080"
        settings.preferredFPS = 60
        settings.maxBitrateMbps = 18
        settings.preferredCodec = "H265"
        settings.preferredColorQuality = "8bit_420"
        settings.hdrEnabled = false
        settings.experimentalNativeNVSTEnabled = false
        return settings
    }

    static var profile: StreamVideoProfile {
        StreamVideoProfile(width: 1920, height: 1080, fps: 60, maxBitrateKbps: 18000)
    }

    static var auth: AuthSession {
        AuthSession(provider: LoginProvider(idpId: "fixture", code: "NVIDIA", displayName: "NVIDIA",
            streamingServiceUrl: "https://eu-netherlands-north.cloudmatchbeta.nvidiagrid.net", priority: 0),
            tokens: AuthTokens(accessToken: "fixture", refreshToken: nil, idToken: nil,
                expiresAt: Date().timeIntervalSince1970 + 3600, clientToken: nil, clientTokenExpiresAt: nil),
            user: UserProfile(userId: "fixture-user", displayName: "Fixture", email: nil, membershipTier: "FREE"))
    }

    static var queuedSession: [String: Any] {
        ["sessionId": "existing-queue", "status": 1,
         "seatSetupInfo": ["queuePosition": 48, "seatSetupStep": 1],
         "sessionControlInfo": ["ip": "np-sof-02.cloudmatchbeta.nvidiagrid.net", "port": 443],
         "connectionInfo": [["usage": 14, "appLevelProtocol": 5,
                             "ip": ".cloudmatchbeta.nvidiagrid.net", "port": 443, "resourcePath": "/nvst/"]],
         "sessionRequestData": ["appId": 100013311,
            "clientRequestMonitorSettings": [["widthInPixels": 1920, "heightInPixels": 1080, "framesPerSecond": 60]],
            "metaData": [["key": "OpenNOWStreamSettingsSignature",
                          "value": StreamSettingsResolver.sessionSignature(for: settings, profile: profile)]]]]
    }

    static var refusal: [String: Any] {
        ["requestStatus": ["statusCode": 11, "statusDescription": "SESSION_LIMIT_EXCEEDED_STATUS 4AF1201A",
                           "unifiedErrorCode": 1_257_316_378],
         "otherUserSessions": [queuedSession], "session": ["sessionId": "rejected-new-allocation", "status": 1]]
    }
}

private class SessionLimitRefusalProtocol: URLProtocol, @unchecked Sendable {
    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        XCTAssertEqual(request.httpMethod, "POST")
        respond(status: 403, payload: SessionLimitTests.refusal)
    }

    func respond(status: Int, payload: [String: Any]) {
        do {
            respond(status: status, data: try JSONSerialization.data(withJSONObject: payload))
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    func respond(status: Int, data: Data) {
        do {
            let response = try XCTUnwrap(HTTPURLResponse(url: XCTUnwrap(request.url), statusCode: status,
                httpVersion: nil, headerFields: ["Content-Type": "application/json"]))
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: data)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    func bodyData() throws -> Data {
        if let body = request.httpBody { return body }
        let stream = try XCTUnwrap(request.httpBodyStream)
        stream.open()
        defer { stream.close() }
        var body = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while true {
            let count = stream.read(&buffer, maxLength: buffer.count)
            if count == 0 { return body }
            if count < 0 { throw stream.streamError ?? URLError(.cannotDecodeContentData) }
            body.append(contentsOf: buffer.prefix(count))
        }
    }

    override func stopLoading() {}
}

private class AccountLibrarySyncProtocol: SessionLimitRefusalProtocol, @unchecked Sendable {
    var responseStatus: Int { 202 }
    var expectedAuthorization: String { "Bearer fixture-id" }

    override func startLoading() {
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.url?.absoluteString, "https://als.geforcenow.com/v1/sync/STEAM")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), expectedAuthorization)
        XCTAssertEqual(request.value(forHTTPHeaderField: "Content-Type"), "application/json")
        XCTAssertEqual(try bodyData(), Data("{}".utf8))
        respond(status: responseStatus, data: Data())
    }
}

private final class UnacceptedAccountLibrarySyncProtocol: AccountLibrarySyncProtocol, @unchecked Sendable {
    override var responseStatus: Int { 200 }
    override var expectedAuthorization: String { "Bearer fixture" }
}

private final class SessionLimitQueueProtocol: SessionLimitRefusalProtocol, @unchecked Sendable {
    override func startLoading() {
        XCTAssertEqual(request.httpMethod, "GET")
        XCTAssertEqual(request.url?.host, "np-sof-02.cloudmatchbeta.nvidiagrid.net")
        XCTAssertEqual(request.url?.path, "/v2/session/existing-queue")
        respond(status: 200, payload: ["requestStatus": ["statusCode": 1], "session": SessionLimitTests.queuedSession])
    }
}

private final class DLSSSessionProtocol: SessionLimitRefusalProtocol, @unchecked Sendable {
    override func startLoading() {
        if let url = request.url,
           URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
            .contains(where: { $0.name == "serviceName" && $0.value == "gfn_pc" }) == true {
            respond(status: 200, payload: ["features": ["features": [
                ["key": "SUPPORTED_DLSS_OVERRIDE_SR", "textValue": "true"],
                ["key": "SUPPORTED_DLSS_OVERRIDE_FG", "textValue": #"["DYNAMIC"]"#],
                ["key": "SUPPORTED_DLSS_OVERRIDE_RR", "textValue": "false"],
                ["key": "SUPPORTED_DLSS_FG_MULTIPLIERS", "setValue": ["3X", "4X", "5X"]]
            ]]])
            return
        }
        var session = SessionLimitTests.queuedSession
        session["sessionId"] = "dlss-create"
        session["status"] = 2
        if request.httpMethod == "POST" || request.httpMethod == "PUT" {
            do {
                let body = try JSONSerialization.jsonObject(with: bodyData()) as? [String: Any]
                let data = try XCTUnwrap(body?["sessionRequestData"] as? [String: Any])
                let features = try XCTUnwrap(data["requestedStreamingFeatures"] as? [String: Any])
                if request.httpMethod == "POST" {
                    XCTAssertEqual(features["dlssOverrides"] as? [String: Int], [
                        "srMode": 3, "srModel": 13, "srScale": 67, "rrModel": 0,
                        "fgMode": 1, "fgModel": 1, "fgMultiplier": 4
                    ])
                } else {
                    XCTAssertEqual(body?["data"] as? String, "RESUME")
                    XCTAssertNil(features["dlssOverrides"])
                    session["gpuType"] = "Resume Fixture GPU"
                }
            } catch {
                client?.urlProtocol(self, didFailWithError: error)
                return
            }
        }
        respond(status: 200, payload: ["requestStatus": ["statusCode": 1], "session": session])
    }
}
