import Foundation
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
#if os(iOS)
import PhotosUI
import UniformTypeIdentifiers
#endif

private enum SettingsCategory: String, CaseIterable, Hashable, Identifiable {
    case general
    case stream
    case input
    case interface
    case advanced
    case account
    case about

    var id: String { rawValue }

    var title: String {
        switch self {
        case .general: return "General"
        case .stream: return "Stream"
        case .input: return "Input"
        case .interface: return "Interface"
        case .advanced: return "Advanced"
        case .account: return "Account"
        case .about: return "About"
        }
    }

    var summary: String {
        switch self {
        case .general: return "Game language, privacy, and app data"
        case .stream: return "Resolution, codec, HDR, region"
        case .input: return "Mouse, keyboard, touch, controller"
        case .interface: return "Appearance, catalog, stats, and sessions"
        case .advanced: return "Experimental features and diagnostics"
        case .account: return "Sign-in, storage, connected stores"
        case .about: return "Version, links, and thanks"
        }
    }

    var pages: [SettingsPage] {
        switch self {
        case .general: return [.gameLanguage, .privacy, .appData]
        case .stream: return [.streamQuality, .dlssOverrides, .video, .connection]
        case .input: return [.keyboard, .pointer, .nativeTouch, .touchController, .controller]
        case .interface: return [.appearance, .catalog, .stats, .streamControls, .sessions]
        case .advanced: return [.experimental, .diagnostics]
        case .account, .about: return []
        }
    }

    var symbolName: String {
        switch self {
        case .general: return "gearshape"
        case .stream: return "play.rectangle"
        case .input: return "keyboard"
        case .interface: return "paintpalette"
        case .advanced: return "flask"
        case .account: return "person.crop.circle"
        case .about: return "info.circle"
        }
    }

    var keywords: [String] {
        switch self {
        case .general:
            return ["general", "privacy", "analytics", "telemetry", "usage", "cache", "reset", "data", "tutorial", "updates"]
        case .stream:
            return ["stream", "preset", "recommended", "resolution", "aspect ratio", "fps", "frame rate", "bitrate", "data", "codec", "color", "hdr", "sharpening", "sharpness", "region", "server", "session proxy", "proxy", "native decoder", "hud", "gpu", "performance overlay", "metal", "metalfx", "upscaling", "stretch"]
        case .input:
            return ["input", "mouse", "sensitivity", "acceleration", "scroll", "pointer", "keyboard", "layout", "language", "clipboard", "paste", "touch", "native touch", "joystick", "stick", "dead zone", "aim", "controller", "rumble", "haptics", "tutorial", "guide", "replay"]
        case .interface:
            return ["interface", "ui", "accent", "color", "theme", "expressive", "outline", "cards", "titles", "favorites", "favourites", "store labels", "card size", "launch page", "stats", "hud", "metrics", "position", "afk", "idle", "keep awake", "server selector", "queue", "live activities", "sound", "chime", "ready", "catalog", "wallpaper", "console", "home", "background", "photo", "session report", "counter"]
        case .advanced:
            return ["advanced", "experimental", "l4s", "diagnostics", "debug", "logs", "codec", "probe", "decoder", "decoders", "hardware", "native", "h264", "h265", "hevc", "av1"]
        case .account:
            return ["account", "login", "logout", "sign in", "saved", "provider", "membership", "subscription", "storage", "hours", "play time", "stores", "steam", "epic", "xbox"]
        case .about:
            return ["about", "version", "build", "github", "repository", "developer", "kiefer", "zortos", "thanks", "credits", "contributors", "community", "licence", "license"]
        }
    }

    init(_ route: SettingsRouteTarget) {
        switch route {
        case .account: self = .account
        case .general: self = .general
        case .stream: self = .stream
        case .input: self = .input
        case .interface: self = .interface
        }
    }

    func matches(_ query: String) -> Bool {
        let tokens = query
            .lowercased()
            .split(whereSeparator: \.isWhitespace)
            .map(String.init)
        guard !tokens.isEmpty else { return true }
        let haystack = ([title, summary] + keywords).joined(separator: " ").lowercased()
        return tokens.allSatisfy { haystack.contains($0) }
    }
}

private enum SettingsDestination: Hashable {
    case category(SettingsCategory)
    case page(SettingsPage)
    case controllerShortcuts
    case privacyPolicy
    case codecs
    case networkLog
}

private enum SettingsBulkClear {
    case defaultLaunchers, favorites

    var prompt: LocalizedStringKey {
        switch self {
        case .defaultLaunchers: return "Clear all default launchers?"
        case .favorites: return "Clear all favorites?"
        }
    }

    var actionTitle: LocalizedStringKey {
        switch self {
        case .defaultLaunchers: return "Clear Default Launchers"
        case .favorites: return "Clear Favorites"
        }
    }
}

private enum SettingsProxyEdit: String, Identifiable {
    case enable, edit

    var id: Self { self }
}

struct SettingsView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @AppStorage("OpenNOW.iOS.setupCompletedVersion") private var setupCompletedVersion = 0
    @Environment(\.openURL) private var openURL
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    // Use the same type-erased path storage as the surrounding tab/split-view
    // navigation. A typed array can trap when SwiftUI compares column paths.
    @State private var path = NavigationPath()
    @State private var bugReportDeck: BugReportPreflightDeck?
    @State private var searchText = ""
    @State private var showingResetConfirmation = false
    @State private var showingResetAppConfirmation = false
    @State private var showingSignOutAllConfirmation = false
    @State private var showingTouchLayoutResetConfirmation = false
    @State private var showingAddAccountProvider = false
    @State private var providerForSignIn: LoginProvider?
    @State private var bulkClear: SettingsBulkClear?
    @State private var proxyEdit: SettingsProxyEdit?
    @State private var connectorPendingDisconnect: AccountConnector?
    #if os(iOS)
    @State private var selectedCatalogWallpaperItem: PhotosPickerItem?
    @State private var activeWallpaperImportID: UUID?
    @State private var catalogWallpaperImportError: String?
    @State private var diagnosticsDocument = DiagnosticsTextDocument(text: "")
    @State private var diagnosticsExportInProgress = false
    @State private var showingDiagnosticsExporter = false
    @State private var diagnosticsExportError: String?
    @State private var diagnosticsExportStatus: String?
    #endif

    private let qualityValues = ["Balanced", "Data Saver", "Quality"]

    private var codecValues: [String] {
        let report = NativeStreamCodecProbe.report()
        var values = ["Auto", "H264"]
        if report.capability(for: .h265)?.launchSafe == true {
            values.append("H265")
        }
        if report.capability(for: .av1)?.launchSafe == true {
            values.append("AV1")
        }
        return values
    }

    var body: some View {
        NavigationStack(path: $path) {
            List {
                accountLandingSection
                if !isSearching { quickSettingsSection }
                settingsCategorySection
            }
            .overlay {
                if isSearching && matchingPages.isEmpty && !accountLandingVisible && !SettingsCategory.about.matches(searchText) {
                    OpenNOWUnavailableView("No Settings Found", systemImage: "magnifyingglass") {
                        Text("Try another search.")
                    }
                }
            }
            .navigationTitle("Settings")
            .searchable(text: $searchText, prompt: "Search settings")
            .navigationDestination(for: SettingsDestination.self, destination: settingsDestination)
        }
        .task(id: store.pendingSettingsRoute) { @MainActor in
            // A sidebar selection can create this view after the route was already set.
            guard let route = store.pendingSettingsRoute, !Task.isCancelled else { return }
            searchText = ""
            path = NavigationPath([SettingsDestination.category(SettingsCategory(route))])
            store.pendingSettingsRoute = nil
        }
        .confirmationDialog("Reset settings?", isPresented: $showingResetConfirmation, titleVisibility: .visible) {
            Button("Reset Settings", role: .destructive) {
                store.resetSettings()
            }
            Button("Cancel", role: .cancel) {}
        }
        .confirmationDialog("Reset app?", isPresented: $showingResetAppConfirmation, titleVisibility: .visible) {
            Button("Reset App", role: .destructive) {
                store.resetApp()
                setupCompletedVersion = 0
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes saved accounts, settings, favorites, launch choices, session data, and cached images from this device.")
        }
        .confirmationDialog(bulkClear?.prompt ?? "Clear saved choices?", isPresented: Binding(
            get: { bulkClear != nil }, set: { if !$0 { bulkClear = nil } }
        ), titleVisibility: .visible, presenting: bulkClear) { action in
            Button(action.actionTitle, role: .destructive) {
                switch action {
                case .defaultLaunchers: store.clearDefaultGameVariants()
                case .favorites: store.clearFavorites()
                }
            }
            Button("Cancel", role: .cancel) {}
        }
        .confirmationDialog("Sign out all accounts?", isPresented: $showingSignOutAllConfirmation, titleVisibility: .visible) {
            Button("Sign Out All Accounts", role: .destructive) {
                store.signOutAll()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Removes all saved GeForce NOW accounts from this device.")
        }
        .sheet(isPresented: $showingAddAccountProvider, onDismiss: signInToAdditionalAccount) {
            ProviderChooserSheet(
                selectedProviderId: store.settings.selectedProviderIdpId,
                confirmationTitle: "Continue",
                onContinue: { providerForSignIn = $0 }
            )
            .environmentObject(store)
        }
        .alert(
            "Disconnect account?",
            isPresented: Binding(
                get: { connectorPendingDisconnect != nil },
                set: { isPresented in
                    if !isPresented {
                        connectorPendingDisconnect = nil
                    }
                }
            ),
            presenting: connectorPendingDisconnect
        ) { connector in
            Button("Disconnect", role: .destructive) {
                Task { await store.disconnectAccountConnector(connector) }
                connectorPendingDisconnect = nil
            }
            Button("Cancel", role: .cancel) {
                connectorPendingDisconnect = nil
            }
        } message: { _ in
            Text("Unlinks this account from GeForce NOW. You can reconnect it later.")
        }
        .confirmationDialog("Reset default touch layout?", isPresented: $showingTouchLayoutResetConfirmation, titleVisibility: .visible) {
            Button("Reset Layout", role: .destructive) {
                store.settings.resetDefaultTouchLayout()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Restores sizes, opacity, padding, and positions in the default layout.")
        }
        .sheet(item: $proxyEdit) { mode in
            SettingsProxyEditor(mode: mode, address: store.settings.sessionProxyUrl) { address in
                var updated = store.settings
                updated.sessionProxyUrl = address
                updated.sessionProxyEnabled = true
                store.settings = updated
            }
        }
        .onChangeCompat(of: store.settings) { _ in
            store.scheduleSettingsSave()
        }
        .onDisappear { store.flushPendingSettingsSave() }
        .onChangeCompat(of: store.settings.queueLiveActivitiesEnabled) { _ in
            store.refreshTrackedSessionSurface()
        }
        .onChangeCompat(of: store.settings.preferredAspectRatio) { _ in
            enforceAvailableResolution()
            applyMetalFXQualityPreset()
        }
        .onChangeCompat(of: store.settings.metalFXUpscalingEnabled) { enabled in
            if enabled { applyMetalFXQualityPreset() }
        }
        .onChangeCompat(of: store.settings.streamerPreferences.stretchStreamToFill) { _ in
            applyMetalFXQualityPreset()
        }
        #if os(iOS)
        .onChangeCompat(of: store.settings.catalogWallpaperEnabled) { enabled in
            if !enabled {
                selectedCatalogWallpaperItem = nil
                activeWallpaperImportID = nil
                catalogWallpaperImportError = nil
            }
        }
        .task(id: selectedCatalogWallpaperItem) {
            if let item = selectedCatalogWallpaperItem { await importCatalogWallpaper(item) }
        }
        #endif
        // Presented from the stack root so both entry points — About and Advanced — reach it.
        .sheet(item: $bugReportDeck) { deck in
            BugReportView(deck: deck) { draft in
                await store.submitBugReport(draft, deck: deck)
            }
            .environmentObject(store)
        }
    }

    private func signInToAdditionalAccount() {
        guard let provider = providerForSignIn else { return }
        providerForSignIn = nil
        Task { await store.signIn(forceAccountSelection: true, provider: provider) }
    }

    @ViewBuilder
    private func settingsDestination(_ destination: SettingsDestination) -> some View {
        switch destination {
        case .category(let category):
            Form {
                settingsDetailContent(for: category)
            }
            .navigationTitle(category.title)
            .navigationBarTitleDisplayMode(.inline)
        case .page(let page):
            Form {
                settingsPageContent(for: page)
            }
            .navigationTitle(page.title)
            .navigationBarTitleDisplayMode(.inline)
        case .controllerShortcuts:
            #if os(iOS)
            NativeStreamControllerShortcutsView(settings: $store.settings)
            #endif
        case .privacyPolicy:
            OpenNOWPrivacyPolicyView()
        case .codecs:
            CodecDiagnosticsView()
        case .networkLog:
            DebugLogView()
        }
    }

    private var quickSettingsSection: some View {
        Section("Quick Settings") {
            quickSettingsLink(.streamQuality, symbol: "speedometer")
            quickSettingsLink(.video, symbol: "display")
            quickSettingsLink(.nativeTouch, symbol: "hand.tap")
        }
    }

    private func quickSettingsLink(_ page: SettingsPage, symbol: String) -> some View {
        NavigationLink(value: SettingsDestination.page(page)) {
            Label(page.title, systemImage: symbol)
        }
    }

    @ViewBuilder
    private var accountLandingSection: some View {
        if accountLandingVisible {
            Section {
                NavigationLink(value: SettingsDestination.category(.account)) {
                    HStack(spacing: 14) {
                        SettingsAccountAvatar(
                            initial: accountLandingInitial,
                            size: 52,
                            selected: true
                        )

                        VStack(alignment: .leading, spacing: 3) {
                            Text(accountLandingTitle)
                                .font(.body.weight(.semibold))
                                .fixedSize(horizontal: false, vertical: true)
                            Text(accountLandingDetail)
                                .font(.subheadline)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .padding(.vertical, 4)
                }
            }
        }
    }

    private var settingsCategorySection: some View {
        Section {
            if isSearching {
                ForEach(matchingPages) { page in
                    settingsPageLink(page)
                }
                if SettingsCategory.about.matches(searchText) {
                    NavigationLink(value: SettingsDestination.category(.about)) {
                        SettingsCategoryLabel(category: .about)
                    }
                }
            } else {
                ForEach(landingCategories) { category in
                    NavigationLink(value: SettingsDestination.category(category)) {
                        SettingsCategoryLabel(category: category)
                    }
                }
            }
        }
    }

    private var isSearching: Bool {
        !searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var matchingPages: [SettingsPage] {
        SettingsPage.allCases.filter { $0.matches(searchText) }
    }

    private func settingsPageLink(_ page: SettingsPage) -> some View {
        NavigationLink(value: SettingsDestination.page(page)) {
            VStack(alignment: .leading, spacing: 3) {
                Text(page.title)
                    .font(.body.weight(.medium))
                Text(page.summary)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            .padding(.vertical, 4)
        }
    }

    @ViewBuilder
    private func settingsDetailContent(for category: SettingsCategory) -> some View {
        if !category.pages.isEmpty {
            Section {
                ForEach(category.pages) { page in
                    settingsPageLink(page)
                }
            }
        }
        switch category {
        case .input:
            inputTutorialSection
        case .account:
            savedAccountsSection
            accountActionsSection
            playTimeSection
            storageAddonSection
            accountConnectorsSection
                .task(id: store.user?.userId) { await store.refreshAccountConnectors() }
        case .about:
            aboutSection
            thanksSection
        default:
            EmptyView()
        }
    }

    @ViewBuilder
    private func settingsPageContent(for page: SettingsPage) -> some View {
        switch page {
        case .gameLanguage:
            Section {
                Picker("Game Language", selection: Binding(
                    get: { StreamSettingsResolver.normalizedGameLanguage(store.settings.gameLanguage) },
                    set: { store.settings.gameLanguage = $0 }
                )) {
                    ForEach(StreamSettingsResolver.gameLanguageOptions, id: \.value) { option in
                        Text(option.label).tag(option.value)
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
            } footer: {
                Text("Applies to new sessions in supported games.")
            }
        case .privacy:
            privacySection
        case .appData:
            dataSection
            inputTutorialSection
        case .streamQuality:
            streamQualitySection
        case .dlssOverrides:
            DLSSOverridesSettings(
                overrides: $store.settings.dlssOverrides,
                entitlements: store.subscription?.dlssOverrideEntitlements,
                signedIn: store.user != nil
            )
        case .video:
            streamVideoSection
        case .connection:
            streamConnectionSection
        case .keyboard:
            inputAudioSection
            inputAudioKeyboardSection
        case .pointer:
            inputPointerSection
        case .nativeTouch:
            inputTouchSection
        case .touchController:
            inputTouchControllerSection
        case .controller:
            #if os(iOS)
            inputControllerSection
            #endif
        case .appearance:
            interfaceAppearanceSection
        case .catalog:
            interfaceCatalogSection
        case .stats:
            streamOverlaySettings
        case .streamControls:
            interfaceStreamControlsSection
        case .sessions:
            interfaceSoundSessionSection
        case .experimental:
            experimentalSection
        case .diagnostics:
            reportProblemSection
            advancedSection
        }
    }

    private var accountLandingVisible: Bool {
        let trimmed = searchText.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty || SettingsCategory.account.matches(trimmed)
    }

    private var savedAccountsSection: some View {
        Section {
            if accountRows.isEmpty {
                Text("No saved accounts on this device.")
                    .foregroundStyle(.secondary)
            } else {
                ForEach(accountRows) { account in
                    savedAccountRow(account)
                }
            }
        } header: {
            Text("Saved Accounts")
        } footer: {
            Text("Switch accounts to use a different library, storage, and store connections.")
        }
    }

    private var accountActionsSection: some View {
        Section("Account Actions") {
            HStack {
                Button {
                    showingAddAccountProvider = true
                } label: {
                    Label("Add Account", systemImage: "person.badge.plus")
                }
                .disabled(store.isAuthenticating)

                Spacer()

                if store.isAuthenticating {
                    HStack(spacing: 8) {
                        ProgressView()
                        Text(store.authenticationPhase ?? String(localized: "Signing In"))
                            .font(.footnote)
                            .foregroundStyle(.secondary)
                    }
                }
            }

            if let error = store.authError ?? store.accountError, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(.red)
            }

            if store.user != nil {
                Button(role: .destructive) {
                    store.signOut()
                } label: {
                    Label("Sign Out Current Account", systemImage: "rectangle.portrait.and.arrow.right")
                }
            }

            if !store.savedAccounts.isEmpty {
                Button(role: .destructive) {
                    showingSignOutAllConfirmation = true
                } label: {
                    Label("Sign Out All Accounts", systemImage: "person.2.slash")
                }
            }
        }
    }

    private var storageAddonSection: some View {
        Section("Cloud Storage") {
            if let storage = store.subscription?.storageAddon {
                let size = displayableAccountAmount(storage.sizeGb)
                let used = displayableAccountAmount(storage.usedGb)
                if let size {
                    LabeledContent("Total", value: formatStorageGb(size))
                }
                if let used {
                    LabeledContent("Used", value: formatStorageGb(used))
                }
                if let size, let used {
                    LabeledContent("Available", value: formatStorageGb(max(size - used, 0)))
                }
                if let size, let used, size > 0 {
                    let usage = min(used / size, 1)
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Storage usage")
                            Spacer()
                            Text(formatStoragePercent(usage))
                                .foregroundStyle(.secondary)
                        }
                        ProgressView(value: usage)
                            .tint(storageUsageTint(usage))
                    }
                }
                if let region = storage.regionName, !region.isEmpty {
                    LabeledContent("Location", value: region)
                }
                Text("Manage storage in your GeForce NOW account.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                Text("No cloud storage add-on.")
                    .foregroundStyle(.secondary)
            }
        }
    }

    private var playTimeSection: some View {
        Section("Play Time") {
            LabeledContent("Membership", value: currentMembershipTier ?? "Unknown")
            LabeledContent("Session Limit", value: sessionLimitDescription)
            if let subscription = store.subscription,
               let total = displayableAccountAmount(subscription.totalHours), total > 0,
               let remaining = displayableAccountAmount(subscription.remainingHours) {
                LabeledContent("Monthly Allowance", value: hoursLabel(total))
                LabeledContent("Monthly Remaining", value: hoursLabel(remaining))
                ProgressView(
                    value: max(total - remaining, 0),
                    total: total
                )
            }
            if let startedAt = store.activeSession?.startedAt {
                // Ticks locally. The store used to publish a new second to every observer once a
                // second so this one row could count; the system animates this without anyone
                // being told anything.
                LabeledContent("Current Session") {
                    Text(startedAt, style: .timer)
                        .monospacedDigit()
                }
            }
        }
    }

    private var accountConnectorsSection: some View {
        let isBusy = store.loadingAccountConnectors || store.connectorActionStore != nil
        return Section("Game Store Connections") {
            if store.loadingAccountConnectors && store.accountConnectors.isEmpty {
                HStack {
                    ProgressView()
                    Text("Loading connections")
                }
            } else if store.accountConnectors.isEmpty {
                OpenNOWUnavailableView(
                    "No Connections Found",
                    systemImage: "link.badge.plus"
                ) {
                    Text("Refresh to check for supported stores.")
                }
                .frame(maxWidth: .infinity)
            } else {
                ForEach(store.accountConnectors.prefix(8)) { connector in
                    HStack(spacing: 12) {
                        StoreGlyph(store: connector.store)
                            .frame(width: 30, height: 30)
                            .accessibilityHidden(true)

                        VStack(alignment: .leading, spacing: 2) {
                            Text(connector.label)
                                .font(.body.weight(.semibold))
                            Text(connectorStatusText(connector))
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }

                        Spacer(minLength: 8)

                        if store.connectorActionStore == connector.store {
                            ProgressView()
                                .accessibilityLabel("Updating \(connector.label)")
                        } else if connector.canSyncLibrary {
                            Button("Sync Library") {
                                Task { await store.syncAccountLibrary(connector) }
                            }
                            .buttonStyle(.bordered)
                            .disabled(isBusy)
                            .accessibilityLabel("Sync \(connector.label) library")

                            Menu {
                                Button("Disconnect", role: .destructive) { connectorPendingDisconnect = connector }
                            } label: {
                                Image(systemName: "ellipsis")
                                    .minimumHitTarget()
                            }
                            .disabled(isBusy)
                            .accessibilityLabel("Manage \(connector.label)")
                        } else if connector.isLinked {
                            Button("Disconnect", role: .destructive) {
                                connectorPendingDisconnect = connector
                            }
                            .buttonStyle(.bordered)
                            .disabled(isBusy)
                            .accessibilityLabel("Disconnect \(connector.label)")
                        } else if connector.supported {
                            Button("Connect") {
                                Task {
                                    await store.connectAccountConnector(connector) { url in
                                        openURL(url)
                                    }
                                }
                            }
                            .buttonStyle(.borderedProminent)
                            .disabled(isBusy)
                            .accessibilityLabel("Connect \(connector.label)")
                        }
                    }
                    .padding(.vertical, 3)
                }
            }

            if let feedback = store.connectorSyncFeedback {
                Text(feedback.message)
                    .font(.footnote)
                    .foregroundStyle(feedback.failed ? Color.red : Color.secondary)
            }

            Button {
                Task { await store.refreshAccountConnectors() }
            } label: {
                Label(store.loadingAccountConnectors ? "Refreshing" : "Refresh Connections", systemImage: "arrow.clockwise")
            }
            .disabled(isBusy)

            Link(destination: store.accountHelpURL) {
                Label("Account Help", systemImage: "questionmark.circle")
            }
        }
    }

    // MARK: Stream

    private var streamQualitySection: some View {
        Section {
            Picker("Preset", selection: streamPresetBinding) {
                ForEach(StreamPreset.allCases) { preset in
                    Text(preset.label).tag(preset)
                }
            }

            Picker("Aspect Ratio", selection: customStreamBinding(\.preferredAspectRatio)) {
                ForEach(StreamSettingsResolver.aspectRatioOptions, id: \.self) { value in
                    Text(value).tag(value)
                }
            }

            Picker("Resolution", selection: streamResolutionBinding) {
                Text("Auto").tag("Auto")
                let choices = StreamSettingsResolver.choices(forAspectRatio: store.settings.preferredAspectRatio)
                let savedResolution = store.settings.preferredResolution
                if savedResolution != "Auto", !choices.contains(where: { $0.value == savedResolution }) {
                    let available = isSavedResolutionAvailable(savedResolution)
                    let label = available || dynamicTypeSize.isAccessibilitySize ? savedResolution : "\(savedResolution) · Unavailable"
                    Text(label)
                        .tag(savedResolution)
                        .disabled(!available)
                }
                ForEach(choices) { choice in
                    let available = resolutionAvailable(choice)
                    let plan = available || dynamicTypeSize.isAccessibilitySize ? nil : choice.requiredPlan.label
                    Text(plan.map { "\(choice.label) · \($0)" } ?? choice.label)
                        .foregroundStyle(available ? .primary : .secondary)
                        .tag(choice.value)
                        .disabled(!available)
                }
            }
            if dynamicTypeSize.isAccessibilitySize, let note = savedResolutionAvailabilityNote {
                Text(note).font(.footnote).foregroundStyle(.secondary)
            }
            Picker("Frame Rate", selection: customStreamBinding(\.preferredFPS)) {
                if !fpsValues.contains(store.settings.preferredFPS) {
                    let requiresUltimate = store.settings.preferredFPS > 60 && (fpsValues.last ?? 60) == 60
                    Text(requiresUltimate ? "\(store.settings.preferredFPS) fps · Ultimate" : "\(store.settings.preferredFPS) fps · Saved")
                        .tag(store.settings.preferredFPS)
                        .disabled(true)
                }
                ForEach(fpsValues, id: \.self) { Text("\($0) fps").tag($0) }
            }

            Picker("Quality", selection: customStreamBinding(\.preferredQuality)) {
                ForEach(qualityValues, id: \.self) { Text($0).tag($0) }
            }

            Picker("Max Bitrate", selection: customStreamBinding(\.maxBitrateMbps)) {
                ForEach(bitrateChoices, id: \.self) { bitrate in
                    Text(bitrateLabel(for: bitrate)).tag(bitrate)
                }
            }

            Toggle("Stretch to Fill", isOn: $store.settings.streamerPreferences.stretchStreamToFill)
        } footer: {
            Text("Up to about \(dataUsageEstimate) for video.")
        }
    }

    private var streamVideoSection: some View {
        Group {
            Section {
                Picker("Codec", selection: codecSelectionBinding) {
                    if !codecValues.contains(store.settings.preferredCodec) {
                        Text("\(store.settings.preferredCodec) · Unavailable")
                            .tag(store.settings.preferredCodec)
                            .disabled(true)
                    }
                    ForEach(codecValues, id: \.self) { Text($0).tag($0) }
                }

                Picker("Color", selection: streamColorBinding) {
                    ForEach([StreamColorQuality.eightBit420, .tenBit420, .tenBit444]) { color in
                        Text(color.label).tag(color.rawValue)
                            .disabled(color == .tenBit444 && !store.settings.experimentalNativeNVSTEnabled)
                    }
                }

                Toggle("HDR", isOn: streamHDRBinding)
                    .disabled(!hdrAvailable && !store.settings.hdrEnabled)
            } header: {
                Text("Format")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    if !hdrAvailable {
                        Text(hdrUnavailableReason)
                    }
                    if NativeStreamVideoCodec.normalized(store.settings.preferredCodec) == .h264 {
                        Text("H.264 uses 8-bit SDR.")
                    }
                    if hdrAvailable || store.settings.hdrEnabled {
                        Text("8-bit turns HDR off. Changes require a new session.")
                    } else {
                        Text("Format changes apply to new sessions.")
                    }
                    if store.settings.experimentalNativeNVSTEnabled || store.settings.preferredColorQuality == StreamColorQuality.tenBit444.rawValue {
                        Text("Experimental 4:4:4 needs H.265, Native NVST, and host and device support.")
                    } else {
                        Text("4:4:4 requires Native NVST.")
                    }
                }
            }

            Section {
                Toggle("Metal 4 Rendering", isOn: $store.settings.metal4Enabled)
                Toggle("MetalFX Upscaling", isOn: $store.settings.metalFXUpscalingEnabled)
                if store.settings.metalFXUpscalingEnabled {
                    Picker("MetalFX Quality", selection: metalFXQualityBinding) {
                        ForEach(MetalFXQualityPreset.allCases) { preset in
                            let resolution = metalFXChoice(preset)
                            let label = dynamicTypeSize.isAccessibilitySize ? preset.label : resolution.map { "\(preset.label) · \($0.label)" } ?? preset.label
                            Text(label).tag(preset)
                                .disabled(preset != .manual && resolution == nil)
                        }
                    }
                    Text(metalFXResolutionSummary)
                        .font(.footnote).foregroundStyle(.secondary)
                }
                Toggle("Stream Sharpening", isOn: $store.settings.streamSharpeningEnabled)
                if store.settings.streamSharpeningEnabled {
                    settingsSlider("Sharpness", value: $store.settings.streamSharpeningAmount,
                                   range: 0...1, step: 0.05, format: percentLabel)
                }
            } header: {
                Text("Rendering")
            } footer: {
                VStack(alignment: .leading, spacing: 4) {
                    if store.settings.metalFXUpscalingEnabled {
                        Text("MetalFX needs supported hardware. Presets set the resolution for new sessions.")
                    }
                    if store.settings.metal4Enabled {
                        Text("Metal 4 requires iOS 26 and supported hardware.")
                    }
                }
            }
        }
    }

    private var streamConnectionSection: some View {
        let proxyIsValid = SessionProxyConfiguration.parse(store.settings.sessionProxyUrl) != nil
        return Section {
            Picker("Region", selection: $store.settings.preferredRegion) {
                Text("Automatic").tag("")
                if !store.settings.preferredRegion.isEmpty,
                   !store.availableRegions.contains(where: { $0.url == store.settings.preferredRegion }) {
                    Text("Saved Region").tag(store.settings.preferredRegion)
                }
                ForEach(store.availableRegions) { region in
                    Text(region.name).tag(region.url)
                }
            }

            Toggle("Skip Server Selector", isOn: $store.settings.hideServerSelector)

            if #available(iOS 17.0, *) {
                Toggle("Native NVST Receiver (Experimental)", isOn: $store.settings.experimentalNativeNVSTEnabled)
                if store.settings.experimentalNativeNVSTEnabled {
                    Text("Applies the next time you start or resume a session.")
                        .font(.caption).foregroundStyle(.secondary)
                }
            }

            Toggle("Session Proxy", isOn: Binding(
                get: { store.settings.sessionProxyEnabled },
                set: { enabled in
                    if enabled {
                        proxyEdit = .enable
                    } else {
                        store.settings.sessionProxyEnabled = false
                    }
                }
            ))

            if store.settings.sessionProxyEnabled {
                Button {
                    proxyEdit = .edit
                } label: {
                    Label("Edit Proxy URL", systemImage: "pencil")
                }
                if !proxyIsValid {
                    Label("Enter a valid proxy URL before launching a game.", systemImage: "exclamationmark.circle")
                        .font(.footnote)
                        .foregroundStyle(.red)
                }
            }
        } footer: {
            if store.settings.sessionProxyEnabled && proxyIsValid {
                Text("Routes launch requests through this address.")
            }
        }
    }

    /// Bitrate in megabits per second converted to the number people are actually billed on.
    private var dataUsageEstimate: String {
        let profile = StreamSettingsResolver.profile(for: store.settings, membershipTier: currentMembershipTier)
        let mbps = Double(profile.maxBitrateKbps) / 1_000
        let gbPerHour = mbps * 3_600 / 8 / 1_000
        return String(format: "%.1f GB per hour", gbPerHour)
    }

    private var hdrUnavailableReason: String {
        if currentMembershipTier == nil {
            return "HDR availability appears when your membership loads."
        }
        if !StreamSettingsResolver.isHDRAvailable(
            subscription: store.subscription,
            fallbackMembershipTier: store.user?.membershipTier
        ) {
            return "HDR needs an Ultimate membership."
        }
        if NativeStreamCodecProbe.report().capability(for: .h265)?.launchSafe != true {
            return "HDR requires H.265 decoding."
        }
        return "This display cannot show HDR."
    }

    // MARK: Input

    private var inputAudioSection: some View {
        Section {
            Toggle("Game Audio", isOn: Binding(
                get: { !store.settings.streamerPreferences.audioMuted },
                set: { store.settings.streamerPreferences.audioMuted = !$0 }
            ))
        } header: {
            Text("Audio")
        } footer: {
            Text("Change audio during a game from stream controls.")
        }
    }

    private var inputAudioKeyboardSection: some View {
        Section {
            Picker("Keyboard Layout", selection: Binding(
                get: { StreamSettingsResolver.normalizedKeyboardLayout(store.settings.keyboardLayout) },
                set: { store.settings.keyboardLayout = $0 }
            )) {
                ForEach(StreamSettingsResolver.keyboardLayoutOptions, id: \.value) { option in
                    Text(option.label).tag(option.value)
                }
            }

            Toggle("Paste Into Games", isOn: $store.settings.clipboardPasteEnabled)
            Toggle("Confirm Before Clearing Game Text", isOn: Binding(
                get: { !store.settings.streamKeyboardClearConfirmationDisabled },
                set: { store.settings.streamKeyboardClearConfirmationDisabled = !$0 }
            ))
        } header: {
            Text("Keyboard")
        } footer: {
            Text("Match the game's keyboard layout. Paste types your clipboard into the game. Clear deletes all text in the active field.")
        }
    }

    private var inputPointerSection: some View {
        Section {
            settingsSlider(
                "Mouse Sensitivity",
                value: $store.settings.mouseSensitivity,
                range: 0.25...3,
                step: 0.05,
                format: { String(format: "%.2f×", $0) }
            )

            Picker("Mouse Acceleration", selection: $store.settings.mouseAcceleration) {
                Text("Off").tag(0)
                Text("Standard").tag(1)
                Text("High").tag(2)
            }

            settingsSlider(
                "Scroll Sensitivity",
                value: Binding(
                    get: { Double(store.settings.mouseScrollSensitivity) },
                    set: { store.settings.mouseScrollSensitivity = Int($0.rounded()) }
                ),
                range: 10...100,
                step: 5,
                format: { _ in scrollSensitivityLabel }
            )

            #if !os(tvOS)
            Toggle("Finger Mouse", isOn: $store.settings.fingerMouseEnabled)

            if store.settings.fingerMouseEnabled {
                Toggle("Tap Clicks Where You Touch", isOn: $store.settings.touch.mouseDirectClick)
            }
            #endif

            Toggle("Controller Mouse Mode", isOn: $store.settings.controllerMouseEmulation)
        } header: {
            Text("Pointer")
        } footer: {
            if store.settings.controllerMouseEmulation {
                Text("Left stick moves the cursor. Right stick scrolls. A clicks and B right-clicks.")
            }
        }
    }

    private var inputTouchSection: some View {
        Section {
            #if !os(tvOS)
            Toggle("Offer Native Touch", isOn: Binding(
                get: { store.settings.touch.nativeTouchMode != .never },
                set: { store.settings.touch.nativeTouchMode = $0 ? .automatic : .never }
            ))

            if StreamSettingsResolver.requiresDesktopColorProvisioning(for: store.settings) {
                Toggle("Native Touch with 4:4:4 (Experimental)",
                       isOn: $store.settings.experimentalDesktop444TouchEnabled)
            }

            if store.settings.touch.nativeTouchMode != .never {
                settingsSlider(
                    "Touch Scroll Speed",
                    value: $store.settings.touch.nativeTouchScrollScale,
                    range: 0.25...2,
                    step: 0.05,
                    format: { _ in touchScrollSpeedLabel }
                )
                settingsSlider(
                    "Tap Stability",
                    value: $store.settings.touch.nativeTouchJitterThreshold,
                    range: 0...24,
                    step: 1,
                    format: { "\(Int($0)) pt" }
                )
            }
            #endif
        } header: {
            Text("Native Touch")
        } footer: {
            Text("Choose Native Touch or Controller when launching a supported game.")
        }
    }

    @ViewBuilder
    private var inputTouchControllerSection: some View {
        #if !os(tvOS)
        Section {
            Toggle("Touch Controller", isOn: $store.settings.streamerPreferences.touchControllerVisible)

            if store.settings.streamerPreferences.touchControllerVisible {
                Picker("Preset", selection: $store.settings.touch.controllerPreset) {
                    ForEach(TouchControllerPreset.allCases) { preset in
                        Text(preset.label).tag(preset)
                    }
                }
                if !store.settings.touch.controllerPreset.supportsControlModeSelection {
                    Text("Virtual sticks")
                        .foregroundStyle(.secondary)
                } else {
                    Picker("Control Layout", selection: $store.settings.touch.controlMode) {
                        ForEach(TouchControlMode.allCases) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                }
                if store.settings.touch.controllerPreset.supportsControlModeSelection && store.settings.touch.controlMode == .splitTouchpad {
                    Text("Drag the left half to move and the right half to look.")
                        .font(.caption).foregroundStyle(.secondary)
                    settingsSlider(
                        "Touchpad Sensitivity",
                        value: $store.settings.touch.touchpadSensitivity,
                        range: 0.5...2,
                        step: 0.05,
                        format: { String(format: "%.0f%%", $0 * 100) }
                    )
                }
                if store.settings.touch.controllerPreset.usesIndependentControls {
                    Text("The center gamepad opens stream controls.")
                        .font(.footnote).foregroundStyle(.secondary)
                }
                Picker("Joystick", selection: $store.settings.touch.joystickMode) {
                    ForEach(TouchJoystickMode.allCases) { mode in
                        Text(mode.label).tag(mode)
                    }
                }
                settingsSlider(
                    "Dead Zone",
                    value: $store.settings.touch.joystickDeadZone,
                    range: 0...0.3,
                    step: 0.01,
                    format: { String(format: "%.0f%%", $0 * 100) }
                )
            }
        }
        if store.settings.streamerPreferences.touchControllerVisible {
            #if os(iOS) && canImport(WebRTC)
            NativeStreamControllerAppearanceSettings(settings: $store.settings.touch)
            #endif
            Section {
                touchLayoutSlider("Layout Scale", keyPath: \.scale, range: 0.6...1.4, step: 0.05)
                touchLayoutSlider("Button Size", keyPath: \.buttonScale, range: 0.65...1.5, step: 0.05)
                touchLayoutSlider("Stick Size", keyPath: \.stickScale, range: 0.65...1.5, step: 0.05)
                touchLayoutSlider("Opacity", keyPath: \.opacity, range: 0.15...1, step: 0.05)
                settingsSlider(
                    "Edge Padding",
                    value: $store.settings.touch.edgePadding,
                    range: 0...72,
                    step: 1,
                    format: { "\(Int($0)) pt" }
                )
                settingsSlider(
                    "Bottom Padding",
                    value: $store.settings.touch.bottomPadding,
                    range: 0...120,
                    step: 1,
                    format: { "\(Int($0)) pt" }
                )
                settingsSlider(
                    "Left Controls Across",
                    value: $store.settings.touch.leftOffsetX,
                    range: -220...220,
                    step: 2,
                    format: { "\(Int($0)) pt" }
                )
                settingsSlider(
                    "Left Controls Up",
                    value: $store.settings.touch.leftOffsetY,
                    range: -160...160,
                    step: 2,
                    format: { "\(Int(-$0)) pt" }
                )
                settingsSlider(
                    "Right Controls Across",
                    value: $store.settings.touch.rightOffsetX,
                    range: -220...220,
                    step: 2,
                    format: { "\(Int($0)) pt" }
                )
                settingsSlider(
                    "Right Controls Up",
                    value: $store.settings.touch.rightOffsetY,
                    range: -160...160,
                    step: 2,
                    format: { "\(Int(-$0)) pt" }
                )
                Button("Reset Default Touch Layout", role: .destructive) {
                    showingTouchLayoutResetConfirmation = true
                }
            } header: {
                Text("Layout")
            } footer: {
                Text("Use Edit Layout during a stream to move controls.")
            }
        }
        #endif
    }

    #if os(iOS)
    private var inputControllerSection: some View {
        Group {
            Section {
                Toggle("Send Controller Input to Game", isOn: $store.settings.streamerPreferences.physicalControllerPassthrough)
                NavigationLink(value: SettingsDestination.controllerShortcuts) {
                    Label("Controller Shortcuts", systemImage: "gamecontroller")
                }
            } header: {
                Text("Game Input")
            }

            Section {
                settingsSlider("Vibration Strength", value: $store.settings.controllerRumbleStrength,
                    range: NativeStreamControllerRumbleGain.range, step: 0.64, format: NativeStreamControllerRumbleGain.label)
                Toggle("Phone Vibration", isOn: $store.settings.phoneRumbleFallback)
            } header: {
                Text("Vibration")
            } footer: {
                Text("Phone vibration works with controllers that lack vibration.")
            }

            if store.settings.controllerTouchPromptDismissed {
                Section {
                    Button("Show Touch Controller Prompt Again") {
                        store.settings.controllerTouchPromptDismissed = false
                    }
                } footer: {
                    Text("Ask about touch controls when a controller is connected at launch.")
                }
            }
        }
    }
    #endif

    private var inputTutorialSection: some View {
        Section {
            Button {
                store.setStreamTutorialCompleted(false)
            } label: {
                Label("Show Controls Tip Again", systemImage: "questionmark.circle")
            }
            .disabled(!store.settings.streamTutorialCompleted)
        }
    }

    private var scrollSensitivityLabel: String {
        switch store.settings.mouseScrollSensitivity {
        case ...20: return "Very fast"
        case 21...40: return "Standard"
        case 41...60: return "Precise"
        default: return "Slow"
        }
    }

    private var touchScrollSpeedLabel: String {
        switch store.settings.touch.nativeTouchScrollScale {
        case ..<0.5: return "Very slow"
        case 0.5..<0.8: return "Slow"
        case 0.8..<1.2: return "Normal"
        case 1.2..<1.6: return "Fast"
        default: return "Very fast"
        }
    }

    /// One slider row shape, so a label, its value and its accessibility value never drift apart.
    /// Stacks at accessibility sizes rather than letting the label and slider collide.
    private func settingsSlider(
        _ title: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        step: Double,
        format: @escaping (Double) -> String
    ) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ViewThatFits(in: .horizontal) {
                HStack {
                    Text(title)
                        .fixedSize(horizontal: true, vertical: false)
                    Spacer(minLength: 12)
                    Text(format(value.wrappedValue))
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .fixedSize(horizontal: true, vertical: false)
                }
                VStack(alignment: .leading, spacing: 3) {
                    Text(title)
                        .fixedSize(horizontal: false, vertical: true)
                    Text(format(value.wrappedValue))
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                }
            }
            .accessibilityHidden(true)
            Slider(value: value, in: range, step: step)
                .accessibilityLabel(title)
                .accessibilityValue(format(value.wrappedValue))
        }
    }

    // MARK: Interface

    private var interfaceAppearanceSection: some View {
        Section {
            Picker("Accent", selection: $store.settings.uiAccent) {
                ForEach(UIAccent.allCases) { accent in
                    Label {
                        Text(accent.label)
                    } icon: {
                        Circle().fill(accent.color)
                    }
                    .tag(accent)
                }
            }

            Toggle("Expressive Surfaces", isOn: $store.settings.expressiveUI)
            Toggle("Animated Selection", isOn: $store.settings.liveSelectedOutlines)
        } footer: {
            if store.settings.expressiveUI {
                Text("Expressive surfaces add gradients and softer cards.")
            }
        }
    }

    private var interfaceCatalogSection: some View {
        let hasCustomCatalogWallpaper = store.settings.catalogWallpaperFilename != nil
        return Section {
            Picker("Open App To", selection: $store.settings.launchPage) {
                ForEach(AppLaunchPage.allCases) { page in
                    Text(page.label).tag(page)
                }
            }
            Toggle("Console Home", isOn: $store.settings.consoleHomeEnabled)
            Toggle("Compact Cards", isOn: $store.settings.compactGameCards)
            Toggle("Card Titles", isOn: $store.settings.showCardTitles)
            Toggle("Store Labels", isOn: $store.settings.showGameStoreLabels)
            Toggle("Favourite Badge", isOn: $store.settings.showFavoriteIconOnGameCards)
            settingsSlider(
                "Card Size",
                value: $store.settings.posterSizeScale,
                range: 0.75...1.4,
                step: 0.05,
                format: { String(format: "%.0f%%", $0 * 100) }
            )
            #if os(iOS)
            Toggle("Catalog Wallpaper", isOn: $store.settings.catalogWallpaperEnabled)
            if store.settings.catalogWallpaperEnabled {
                if !hasCustomCatalogWallpaper {
                    Picker("Wallpaper", selection: $store.settings.catalogWallpaperPreset) {
                        ForEach(CatalogWallpaperPreset.allCases) { preset in
                            Text(preset.label).tag(preset)
                        }
                    }
                } else {
                    LabeledContent("Wallpaper", value: "Custom image")
                }

                PhotosPicker(selection: $selectedCatalogWallpaperItem, matching: .images) {
                    Label(
                        hasCustomCatalogWallpaper ? "Replace Image" : "Choose Image",
                        systemImage: "photo.on.rectangle"
                    )
                }
                .disabled(activeWallpaperImportID != nil)

                if activeWallpaperImportID != nil {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text("Preparing wallpaper…").foregroundStyle(.secondary)
                    }
                }

                if hasCustomCatalogWallpaper {
                    Button("Use a Built-in Wallpaper") {
                        resetCatalogWallpaperImage()
                    }
                }

                if let catalogWallpaperImportError {
                    Text(catalogWallpaperImportError)
                        .font(.footnote)
                        .foregroundStyle(OpenNOWPalette.statusPoor)
                }
            }
            #endif
        }
    }

    @ViewBuilder
    private var streamOverlaySettings: some View {
        Section {
            Toggle("Show Stats While Streaming", isOn: $store.settings.showStatsOverlay)
        } footer: {
            if store.settings.showStatsOverlay && store.settings.hideStreamButtons {
                Text("In Immersive Mode, double-tap the top edge to show stats.")
            }
        }

        Section("Appearance") {
            Picker("Style", selection: $store.settings.streamerPreferences.statsStyle) {
                ForEach(StreamStatsStyle.allCases) { style in
                    Text(LocalizedStringKey(style.label)).tag(style)
                }
            }
            Picker("Position", selection: $store.settings.streamerPreferences.statsPosition) {
                ForEach(StreamStatsPosition.allCases) { position in
                    Text(LocalizedStringKey(position.label)).tag(position)
                }
            }
        }

        #if os(iOS) && canImport(WebRTC)
        if store.settings.showStatsOverlay {
            Section("Preview") {
                StreamOverlaySettingsPreview(
                    preferences: store.settings.streamerPreferences,
                    metrics: store.settings.streamStatsMetrics,
                    style: store.settings.streamerPreferences.statsStyle
                )
            }
        }
        #endif

        StreamOverlayMetricSections(
            metrics: $store.settings.streamStatsMetrics,
            showClock: $store.settings.streamerPreferences.showStatsClock
        )
    }

    private var interfaceStreamControlsSection: some View {
        Section {
            Toggle("Immersive Mode", isOn: $store.settings.hideStreamButtons)
            Toggle("Keep Session Awake", isOn: $store.settings.showAntiAfkIndicator)
        } footer: {
            Text("In Immersive Mode, double-tap near the top to show controls and stats. Keep Session Awake moves the cursor after two idle minutes.")
        }
    }

    @ViewBuilder
    private var interfaceSoundSessionSection: some View {
        Section {
            Toggle("Session Counter", isOn: $store.settings.sessionCounterEnabled)
            Toggle("Session Report", isOn: $store.settings.showSessionReportAfterStream)
            Toggle("Chime When Ready", isOn: $store.settings.queueReadySound)
            #if !os(tvOS)
            Toggle("Queue Live Activities", isOn: $store.settings.queueLiveActivitiesEnabled)
            #endif
        }
        Section {
            NavigationLink {
                StreamSessionsView(history: store.sessionHistory)
            } label: {
                Label("Session History", systemImage: "clock.arrow.circlepath")
            }
        }
    }

    private var landingCategories: [SettingsCategory] {
        [.general, .stream, .input, .interface, .advanced, .about]
    }

    private var privacySection: some View {
        Section {
            Label("No Usage Analytics", systemImage: "checkmark.shield")
            NavigationLink(value: SettingsDestination.privacyPolicy) {
                Label("Privacy Policy", systemImage: "hand.raised")
            }
        } footer: {
            Text("You choose when to share diagnostics.")
        }
    }

    private var experimentalSection: some View {
        Section {
            Toggle("L4S Low Latency", isOn: $store.settings.enableL4S)
        } footer: {
            Text("L4S requires server support. If a game fails to launch, turn this off and retry.")
        }
    }

    private var reportProblemSection: some View {
        Section {
            Button {
                bugReportDeck = store.bugReportPreflightDeck()
            } label: {
                Label("Report a Problem", systemImage: "ladybug")
            }
        }
    }

    private var advancedSection: some View {
        Section {
            NavigationLink(value: SettingsDestination.codecs) {
                Label("Decoders", systemImage: "cpu")
            }
            NavigationLink(value: SettingsDestination.networkLog) {
                Label("Network Log", systemImage: "list.bullet.rectangle")
            }
            LabeledContent("Preferred Codec", value: store.settings.preferredCodec)
            LabeledContent("Stream Profile", value: headerSummary)
            LabeledContent("Color", value: selectedColorQualityLabel)
            LabeledContent("HDR", value: hdrAvailable ? (store.settings.hdrEnabled ? "On" : "Off") : "Unavailable")
            #if os(iOS)
            Button {
                diagnosticsExportInProgress = true
                diagnosticsExportError = nil
                diagnosticsExportStatus = nil
                Task {
                    defer { diagnosticsExportInProgress = false }
                    do {
                        let pasteURL = try await store.uploadDiagnosticsPaste()
                        UIPasteboard.general.string = store.diagnosticsClipboardSummary(pasteURL: pasteURL)
                        diagnosticsExportStatus = "Copied the summary and log link."
                    } catch is CancellationError {
                        return
                    } catch {
                        diagnosticsExportError = error.localizedDescription
                    }
                }
            } label: {
                Label("Upload Redacted Logs & Copy Summary", systemImage: "doc.on.clipboard")
            }
            .disabled(diagnosticsExportInProgress)

            Button {
                diagnosticsExportInProgress = true
                diagnosticsExportError = nil
                diagnosticsExportStatus = nil
                Task {
                    diagnosticsDocument = DiagnosticsTextDocument(
                        text: await store.makeDiagnosticsExport()
                    )
                    diagnosticsExportInProgress = false
                    showingDiagnosticsExporter = true
                }
            } label: {
                Label("Export Extensive Logs", systemImage: "square.and.arrow.up")
            }
            .disabled(diagnosticsExportInProgress)
            .fileExporter(
                isPresented: $showingDiagnosticsExporter,
                document: diagnosticsDocument,
                contentType: .plainText,
                defaultFilename: store.diagnosticsExportFileName
            ) { result in
                if case .failure(let error) = result {
                    diagnosticsExportError = error.localizedDescription
                }
            }

            if diagnosticsExportInProgress {
                HStack(spacing: 10) {
                    ProgressView()
                    Text("Redacting logs…")
                        .foregroundStyle(.secondary)
                }
            }
            if let diagnosticsExportStatus {
                Text(diagnosticsExportStatus)
                    .font(.footnote)
                    .foregroundStyle(.green)
            }
            if let diagnosticsExportError {
                Text(diagnosticsExportError)
                    .font(.footnote)
                    .foregroundStyle(.red)
            }
            #else
            ShareLink(item: store.diagnosticsReport) {
                Label("Share Redacted Diagnostics", systemImage: "square.and.arrow.up")
            }
            #endif
        } header: {
            Text("Diagnostics")
        } footer: {
            Text("Exports include redacted app, device, network, and stream data. Anyone with the uploaded log link can open it for 7 days.")
        }
    }

    private var dataSection: some View {
        Section("Data") {
            Button {
                setupCompletedVersion = 0
            } label: {
                Label("Open Quick Setup", systemImage: "sparkles")
            }

            Button {
                Task { await store.refreshCatalog() }
            } label: {
                Label(store.isLoadingGames ? "Reloading Catalog" : "Reload Catalog", systemImage: "arrow.clockwise")
            }
            .disabled(store.isLoadingGames)

            Button {
                store.clearImageCache()
            } label: {
                Label("Clear Image Cache", systemImage: "trash")
            }

            if !store.settings.defaultGameVariantIds.isEmpty {
                Button(role: .destructive) {
                    bulkClear = .defaultLaunchers
                } label: {
                    Label(SettingsBulkClear.defaultLaunchers.actionTitle, systemImage: "star.slash")
                }
            }

            if !store.settings.favoriteGameIds.isEmpty {
                Button(role: .destructive) {
                    bulkClear = .favorites
                } label: {
                    Label(SettingsBulkClear.favorites.actionTitle, systemImage: "heart.slash")
                }
            }

            Button(role: .destructive) {
                showingResetConfirmation = true
            } label: {
                Label("Reset Settings", systemImage: "arrow.counterclockwise")
            }

            Button(role: .destructive) {
                showingResetAppConfirmation = true
            } label: {
                Label("Reset App", systemImage: "arrow.triangle.2.circlepath")
            }
        }
    }

    private var aboutSection: some View {
        Section("About") {
            Button {
                bugReportDeck = store.bugReportPreflightDeck()
            } label: {
                Label("Report a Problem", systemImage: "ladybug")
            }

            LabeledContent("OpenNOW iOS", value: "Version \(appVersion)")
            LabeledContent("Build", value: buildNumber)
            LabeledContent("Platform", value: OpenNOWPlatform.displayName)
            Link(destination: URL(string: "https://github.com/OpenCloudGaming/OpenNOW")!) {
                Label("OpenNOW Repository", systemImage: "chevron.left.forwardslash.chevron.right")
            }
            Link(destination: URL(string: "https://github.com/Kief5555")!) {
                Label("Kiefer", systemImage: "person.crop.circle")
            }
            Link(destination: URL(string: "https://github.com/zortos293")!) {
                Label("Zortos", systemImage: "person.crop.circle")
            }
        }
    }

    private var thanksSection: some View {
        Section("Thanks") {
            Text("Thanks to the people helping improve OpenNOW for everyone.")
                .foregroundStyle(.secondary)
            LabeledContent("DarkevilPT", value: "Community support")
        }
    }

    private func savedAccountRow(_ account: SavedAccount) -> some View {
        let selected = account.userId == store.user?.userId

        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                SettingsAccountAvatar(
                    initial: accountInitial(account),
                    size: 38,
                    selected: selected
                )

                VStack(alignment: .leading, spacing: 2) {
                    Text(account.displayName.isEmpty ? "NVIDIA Account" : account.displayName)
                        .font(.body.weight(.semibold))
                        .lineLimit(1)
                    Text(accountSubtitle(account))
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                if store.switchingAccountUserId == account.userId {
                    ProgressView()
                        .accessibilityLabel("Switching account")
                } else if selected {
                    Text("Active")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.green)
                } else {
                    Button("Switch") {
                        Task { await store.switchAccount(to: account.userId) }
                    }
                    .buttonStyle(.bordered)
                    .disabled(store.switchingAccountUserId != nil || store.isAuthenticating)
                }
            }
        }
        .padding(.vertical, 3)
    }

    private func touchLayoutSlider(
        _ title: String,
        keyPath: WritableKeyPath<TouchControlLayout, Double>,
        range: ClosedRange<Double>,
        step: Double
    ) -> some View {
        settingsSlider(title, value: touchLayoutBinding(keyPath), range: range, step: step,
                       format: percentLabel)
    }

    private func touchLayoutBinding(
        _ keyPath: WritableKeyPath<TouchControlLayout, Double>,
        profile: String = "default"
    ) -> Binding<Double> {
        Binding(
            get: {
                store.settings.touchLayout(for: profile)[keyPath: keyPath]
            },
            set: { newValue in
                var settings = store.settings
                var layout = settings.touchLayout(for: profile)
                layout[keyPath: keyPath] = newValue
                settings.touchControlLayouts[profile] = layout
                store.settings = settings
            }
        )
    }

    private var accountRows: [SavedAccount] {
        if !store.savedAccounts.isEmpty {
            return store.savedAccounts
        }
        guard let user = store.user else { return [] }
        let fallbackProvider = store.authProviderCode ?? "NVIDIA"
        return [
            SavedAccount(
                userId: user.userId,
                displayName: user.displayName,
                email: user.email,
                membershipTier: store.subscription?.membershipTier ?? user.membershipTier,
                providerCode: fallbackProvider
            )
        ]
    }

    private var landingAccount: SavedAccount? {
        accountRows.first { $0.userId == store.user?.userId } ?? accountRows.first
    }

    private var accountLandingTitle: String {
        landingAccount?.displayName.nonEmpty
            ?? store.user?.displayName.nonEmpty
            ?? "NVIDIA Account"
    }

    private var accountLandingDetail: String {
        let email = landingAccount?.email?.nonEmpty ?? store.user?.email?.nonEmpty
        let tier = store.subscription?.membershipTier.nonEmpty
            ?? landingAccount?.membershipTier.nonEmpty
            ?? store.user?.membershipTier.nonEmpty
        let detail = [email, tier].compactMap { $0 }.joined(separator: " - ")
        if !detail.isEmpty {
            return detail
        }
        return store.user == nil && landingAccount == nil ? "Sign in to sync your GeForce NOW account" : "Manage account"
    }

    private var accountLandingInitial: String {
        if let first = accountLandingTitle.first {
            return String(first).uppercased()
        }
        return "N"
    }

    private func accountInitial(_ account: SavedAccount) -> String {
        if let first = account.displayName.first ?? account.email?.first {
            return String(first).uppercased()
        }
        return "N"
    }

    private func accountSubtitle(_ account: SavedAccount) -> String {
        [account.email, account.providerCode, account.membershipTier]
            .compactMap { value in
                let trimmed = value?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
                return trimmed.isEmpty ? nil : trimmed
            }
            .joined(separator: " - ")
    }

    private func displayableAccountAmount(_ value: Double?) -> Double? {
        guard let value, value.isFinite, value >= 0, value < Double(Int.max) else { return nil }
        return value
    }

    private func formatStorageGb(_ value: Double) -> String {
        "\(value.formatted(.number.precision(.fractionLength(0...1)))) GB"
    }

    private func formatStoragePercent(_ value: Double) -> String {
        "\(Int((value * 100).rounded()))% used"
    }

    private func percentLabel(_ value: Double) -> String {
        "\(Int((value * 100).rounded()))%"
    }

    private func storageUsageTint(_ value: Double) -> Color {
        if value >= 0.9 { return .red }
        if value >= 0.75 { return .orange }
        return .accentColor
    }

    private func connectorStatusText(_ connector: AccountConnector) -> String {
        if connector.isLinked {
            let identity = cleanConnectorIdentity(connector.userDisplayName)
                ?? cleanConnectorIdentity(connector.userIdentifier)
            let sync = connector.syncedGameCount.map { "\($0) synced games" }
                ?? cleanConnectorState(connector.syncState)
            let summary = [identity, sync]
                .compactMap(\.self)
                .joined(separator: " - ")
            return summary.isEmpty ? "Connected" : summary
        }
        if connector.required {
            return "Required for some launches"
        }
        return connector.supported ? "Not connected" : "Unsupported"
    }

    private func cleanConnectorIdentity(_ value: String?) -> String? {
        guard var cleaned = value?.trimmingCharacters(in: .whitespacesAndNewlines), !cleaned.isEmpty else {
            return nil
        }
        cleaned = cleaned
            .replacingOccurrences(of: "[N/A]", with: "")
            .replacingOccurrences(of: "(N/A)", with: "")
            .replacingOccurrences(of: "N/A", with: "")
            .trimmingCharacters(in: CharacterSet(charactersIn: " -_/[]()").union(.whitespacesAndNewlines))
        guard !cleaned.isEmpty, cleaned.lowercased() != "null" else {
            return nil
        }
        return cleaned.contains("@") ? nil : cleaned
    }

    private func cleanConnectorState(_ value: String?) -> String? {
        guard let state = value?.trimmingCharacters(in: .whitespacesAndNewlines), !state.isEmpty else {
            return nil
        }
        switch state.uppercased() {
        case "SYNC_SUCCESS", "SUCCESS", "CONNECTED":
            return "Synced"
        case "SYNC_FAILED", "FAILED":
            return "Sync failed"
        case "SYNCING", "IN_PROGRESS":
            return "Syncing"
        default:
            return state
                .replacingOccurrences(of: "_", with: " ")
                .lowercased()
                .capitalized
        }
    }

    private var hdrAvailable: Bool {
        store.canRequestHDR
    }

    private var currentMembershipTier: String? {
        store.subscription?.membershipTier.nonEmpty ?? store.user?.membershipTier.nonEmpty
    }

    private var fpsValues: [Int] {
        StreamSettingsResolver.plan(for: currentMembershipTier) >= .ultimate
            ? [30, 60, 90, 120]
            : [30, 60]
    }

    private var bitrateChoices: [Int] {
        let presets = StreamSettingsResolver.bitrateOptionsMbps
        let selected = store.settings.maxBitrateMbps
        return presets.contains(selected) ? presets : (presets + [selected]).sorted()
    }

    private var streamPresetBinding: Binding<StreamPreset> {
        Binding(
            get: { store.settings.streamPreset },
            set: { preset in
                var updated = StreamSettingsResolver.settings(
                    store.settings,
                    applying: preset,
                    membershipTier: currentMembershipTier ?? "Free"
                )
                updated.metalFXQualityPreset = .manual
                store.settings = updated
            }
        )
    }

    private var streamColorBinding: Binding<String> {
        Binding(get: { StreamSettingsResolver.colorQuality(for:store.settings).rawValue },set: { value in
            guard let color = StreamColorQuality(rawValue:value) else { return }
            store.setStreamColor(color)
        })
    }

    private var streamHDRBinding: Binding<Bool> {
        Binding(get: { store.settings.hdrEnabled },set: { store.setStreamHDR($0) })
    }

    private var streamResolutionBinding: Binding<String> {
        Binding(get: { store.settings.preferredResolution }, set: { value in
            var updated = store.settings
            updated.preferredResolution = value
            updated.streamPreset = .custom
            updated.metalFXQualityPreset = .manual
            store.settings = updated
        })
    }

    private var metalFXQualityBinding: Binding<MetalFXQualityPreset> {
        Binding(get: { store.settings.metalFXQualityPreset }, set: { preset in
            store.settings.metalFXQualityPreset = preset
            applyMetalFXQualityPreset()
        })
    }

    private var metalFXDisplaySize: CGSize {
        #if canImport(UIKit)
        let size = UIScreen.main.nativeBounds.size
        return CGSize(width: max(size.width, size.height), height: min(size.width, size.height))
        #else
        return .zero
        #endif
    }

    private func metalFXChoice(_ preset: MetalFXQualityPreset) -> StreamSettingsResolver.StreamResolutionChoice? {
        StreamSettingsResolver.metalFXResolution(preset: preset, aspectRatio: store.settings.preferredAspectRatio,
            displaySize: metalFXDisplaySize, stretch: store.settings.streamerPreferences.stretchStreamToFill,
            membershipTier: currentMembershipTier)
    }

    private func applyMetalFXQualityPreset() {
        guard store.settings.metalFXUpscalingEnabled,
              store.settings.metalFXQualityPreset != .manual else { return }
        guard let choice = metalFXChoice(store.settings.metalFXQualityPreset) else {
            store.settings.metalFXQualityPreset = .manual
            return
        }
        var updated = store.settings
        updated.preferredResolution = choice.value
        updated.streamPreset = .custom
        if updated != store.settings { store.settings = updated }
    }

    private var metalFXResolutionSummary: String {
        let profile = StreamSettingsResolver.profile(for: store.settings, membershipTier: currentMembershipTier)
        let source = CGSize(width: profile.width, height: profile.height)
        let target = NativeStreamVideoEffectsPolicy.presentationSize(source: source,
            display: metalFXDisplaySize, stretch: store.settings.streamerPreferences.stretchStreamToFill)
        let eligible = NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: target) != nil
        guard eligible else { return String(localized: "No upscale at this resolution.") }
        return String(localized: "\(profile.width) × \(profile.height) → \(Int(target.width.rounded())) × \(Int(target.height.rounded())) (estimated)")
    }

    private func customStreamBinding<Value>(
        _ keyPath: WritableKeyPath<AppSettings, Value>
    ) -> Binding<Value> {
        Binding(
            get: { store.settings[keyPath: keyPath] },
            set: { value in
                var settings = store.settings
                settings[keyPath: keyPath] = value
                settings.streamPreset = .custom
                store.settings = settings
            }
        )
    }

    #if os(iOS)
    @MainActor
    private func importCatalogWallpaper(_ item: PhotosPickerItem) async {
        let importID = UUID()
        activeWallpaperImportID = importID
        catalogWallpaperImportError = nil
        defer {
            if activeWallpaperImportID == importID {
                activeWallpaperImportID = nil
                selectedCatalogWallpaperItem = nil
            }
        }

        do {
            guard let data = try await item.loadTransferable(type: Data.self) else {
                throw CatalogWallpaperStorageError.invalidImage
            }
            let filename = try await Task.detached(priority: .userInitiated) {
                try CatalogWallpaperStorage.storeSelectedImageData(data)
            }.value
            guard !Task.isCancelled, activeWallpaperImportID == importID,
                  selectedCatalogWallpaperItem == item, store.settings.catalogWallpaperEnabled else {
                if let stagedImage = CatalogWallpaperStorage.wallpaperURL(for: filename) {
                    try? FileManager.default.removeItem(at: stagedImage)
                }
                return
            }
            store.settings.catalogWallpaperFilename = filename
            store.persistSettings()
            CatalogWallpaperStorage.pruneManagedWallpapers(keeping: filename)
        } catch is CancellationError {
            return
        } catch {
            if !Task.isCancelled, activeWallpaperImportID == importID {
                catalogWallpaperImportError = error.localizedDescription
            }
        }
    }

    private func resetCatalogWallpaperImage() {
        selectedCatalogWallpaperItem = nil
        store.settings.catalogWallpaperFilename = nil
        store.settings.catalogWallpaperEnabled = true
        store.persistSettings()
        CatalogWallpaperStorage.pruneManagedWallpapers(keeping: nil)
        catalogWallpaperImportError = nil
    }
    #endif

    private var sessionLimitDescription: String {
        let tier = (currentMembershipTier ?? "").uppercased()
        if tier.contains("ULTIMATE") || tier.contains("RTX3080") {
            return "8 hours"
        }
        if tier.contains("PERFORMANCE") || tier.contains("PRIORITY") || tier.contains("PREMIUM") || tier.contains("FOUNDERS") {
            return "6 hours"
        }
        return "1 hour"
    }

    private func hoursLabel(_ value: Double) -> String {
        "\(value.formatted(.number.precision(.fractionLength(0...1)))) hr"
    }

    private var headerSummary: String {
        let profile = StreamSettingsResolver.profile(for: store.settings, membershipTier: currentMembershipTier)
        return "\(profile.width)x\(profile.height) @ \(profile.fps) fps"
    }

    private var selectedColorQualityLabel: String {
        StreamSettingsResolver.colorQuality(for:store.settings).label
    }

    private var appVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "1.0"
    }

    private var buildNumber: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
    }

    private func bitrateLabel(for value: Int) -> String {
        value == 0 ? "Auto" : "\(value) Mbps"
    }

    private func resolutionAvailable(_ choice: StreamSettingsResolver.StreamResolutionChoice) -> Bool {
        StreamSettingsResolver.isResolutionAvailable(choice, membershipTier: currentMembershipTier)
    }

    private func isSavedResolutionAvailable(_ value: String) -> Bool {
        StreamSettingsResolver.normalizedResolution(value, aspectRatio: store.settings.preferredAspectRatio,
                                                   maxPlan: StreamSettingsResolver.plan(for: currentMembershipTier)) == value
    }

    private var savedResolutionAvailabilityNote: String? {
        let value = store.settings.preferredResolution
        guard value != "Auto" else { return nil }
        if let choice = StreamSettingsResolver.resolutionChoice(value: value, aspectRatio: store.settings.preferredAspectRatio) {
            guard !resolutionAvailable(choice), let plan = choice.requiredPlan.label else { return nil }
            return String(localized: "This resolution requires \(plan).")
        }
        return isSavedResolutionAvailable(value) ? nil : String(localized: "This resolution is unavailable.")
    }

    private func enforceAvailableResolution() {
        guard store.settings.preferredResolution != "Auto" else { return }
        if let selected = StreamSettingsResolver.resolutionChoice(
                value: store.settings.preferredResolution,
                aspectRatio: store.settings.preferredAspectRatio
              ) {
            if !resolutionAvailable(selected) {
                store.settings.preferredResolution = "Auto"
            }
            return
        }
        store.settings.preferredResolution = "Auto"
    }

    private var codecSelectionBinding: Binding<String> {
        Binding(
            get: { store.settings.preferredCodec },
            set: { value in
                guard codecValues.contains(value) else { return }
                var settings = store.settings
                settings.preferredCodec = value
                settings.streamPreset = .custom
                store.settings = settings
            }
        )
    }
}

private struct SettingsProxyEditor: View {
    @Environment(\.dismiss) private var dismiss
    @State private var address: String
    let mode: SettingsProxyEdit
    let onSave: (String) -> Void

    init(mode: SettingsProxyEdit, address: String, onSave: @escaping (String) -> Void) {
        self.mode = mode
        _address = State(initialValue: address)
        self.onSave = onSave
    }

    private var trimmedAddress: String {
        address.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var isValid: Bool {
        SessionProxyConfiguration.parse(trimmedAddress) != nil
    }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("https://proxy.example:8080", text: $address)
                        .textInputAutocapitalization(.never)
                        .textContentType(.URL)
                        .keyboardType(.URL)
                        .autocorrectionDisabled()
                        .submitLabel(.done)
                        .onSubmit(save)
                        .accessibilityLabel("Proxy URL")
                    if !trimmedAddress.isEmpty && !isValid {
                        Text("Enter an HTTP or HTTPS proxy URL.")
                            .font(.footnote)
                            .foregroundStyle(.red)
                    }
                } header: {
                    Text("Proxy URL")
                } footer: {
                    Text("Use a proxy you trust with account information.")
                }
            }
            .navigationTitle("Session Proxy")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button(mode == .enable ? "Enable Proxy" : "Save", action: save)
                        .disabled(!isValid)
                }
            }
        }
    }

    private func save() {
        guard isValid else { return }
        onSave(trimmedAddress)
        dismiss()
    }
}

private struct StreamOverlayMetricSections: View {
    @Binding var metrics: StreamStatsMetrics
    @Binding var showClock: Bool

    var body: some View {
        Section("Connection") {
            metricToggle("Ping", \.ping)
            metricToggle("Bitrate", \.bitrate)
            metricToggle("Packet Loss", \.packetLoss)
            metricToggle("Server", \.location)
            metricToggle("Network Type", \.connection)
        }

        Section("Video") {
            metricToggle("Frame Rate", \.fps)
            metricToggle("Displayed FPS", \.displayedFPS)
            metricToggle("Resolution", \.resolution)
            metricToggle("Decode Time", \.latency)
            metricToggle("Codec", \.codec)
            metricToggle("Renderer Status", \.renderer)
            metricToggle("GPU", \.gpu)
        }

        Section("Device") {
            metricToggle("Battery", \.battery)
            metricToggle("Session Battery", \.sessionBattery)
            Toggle("Clock", isOn: $showClock)
        }
    }

    private func metricToggle(_ title: LocalizedStringKey, _ keyPath: WritableKeyPath<StreamStatsMetrics, Bool>) -> some View {
        let isLastEnabled = metrics[keyPath: keyPath] && metrics.enabledCount == 1
        return Toggle(title, isOn: Binding(
            get: { metrics[keyPath: keyPath] },
            set: { newValue in
                guard newValue || metrics.enabledCount > 1 else { return }
                metrics[keyPath: keyPath] = newValue
            }
        ))
        .disabled(isLastEnabled)
        .accessibilityHint(isLastEnabled ? Text("Keep at least one metric selected.") : Text(""))
    }
}

private struct OpenNOWPrivacyPolicyView: View {
    var body: some View {
        List {
            Section("Overview") {
                Text("OpenNOW is a client for a GeForce NOW account you provide. OpenNOW does not sell personal information, serve its own advertising, or run usage analytics.")
            }

            Section("Information on This Device") {
                Text("Account authorization tokens are stored in Apple Keychain. App preferences, a selected catalog wallpaper, a random device identifier, catalog cache, favorites, launcher choices, and resumable-session state are stored locally so the app can work reliably across launches.")
            }

            Section("Services You Contact") {
                Text("When you sign in, browse games, link stores, or start a stream, the app communicates directly with NVIDIA and the selected GeForce NOW alliance provider. Those services receive the account, device, network, and session information needed to provide their service under their own privacy terms.")
                Text("Free-tier server selection can contact PrintedWaste queue endpoints. OpenNOW does not send OAuth passwords to PrintedWaste.")
                Text("If you explicitly choose Upload Redacted Logs, OpenNOW sends a strictly sanitized diagnostic artifact to paste.rtech.support. The unlisted paste expires after seven days. The app does not upload diagnostics automatically.")
            }

            Section("Apple Features") {
                Text("If enabled, queue status can be shown using local notifications and Live Activities. These features are processed by the app and Apple system services on your device.")
            }

            Section("Your Choices") {
                Text("You can sign out one or all accounts, clear cached images and catalog data, reset settings, or reset the entire app from Settings. Resetting removes locally stored OpenNOW data and Keychain credentials.")
            }

            Section("Contact") {
                Link("Open an OpenNOW privacy issue", destination: URL(string: "https://github.com/OpenCloudGaming/OpenNOW/issues")!)
            }
        }
        .navigationTitle("Privacy Policy")
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct SettingsCategoryLabel: View {
    let category: SettingsCategory

    var body: some View {
        Label {
            VStack(alignment: .leading, spacing: 2) {
                Text(category.title)
                    .font(.body.weight(.medium))
                Text(category.summary)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } icon: {
            Image(systemName: category.symbolName)
                .frame(width: 28)
        }
        .padding(.vertical, 4)
    }
}

private struct SettingsAccountAvatar: View {
    let initial: String
    let size: CGFloat
    let selected: Bool

    var body: some View {
        ZStack {
            Circle()
                .fill(
                    LinearGradient(
                        colors: [
                            Color(red: 0.08, green: 0.14, blue: 0.10),
                            Color(red: 0.035, green: 0.07, blue: 0.055),
                        ],
                        startPoint: .topLeading,
                        endPoint: .bottomTrailing
                    )
                )
            Circle()
                .stroke(
                    selected ? brandAccent.opacity(0.90) : Color.white.opacity(0.18),
                    lineWidth: selected ? 2 : 1
                )
            Text(initial)
                .font(.system(size: size * 0.38, weight: .bold, design: .rounded))
                .foregroundStyle(Color.white)
        }
        .frame(width: size, height: size)
        .accessibilityHidden(true)
    }
}

#if os(iOS)
private struct DiagnosticsTextDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.plainText] }

    var text: String

    init(text: String) {
        self.text = text
    }

    init(configuration: ReadConfiguration) throws {
        guard let data = configuration.file.regularFileContents,
              let text = String(data: data, encoding: .utf8) else {
            throw CocoaError(.fileReadCorruptFile)
        }
        self.text = text
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(text.utf8))
    }
}
#endif

struct DLSSOverridesSettings: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Binding var overrides: DLSSOverrides
    let entitlements: DLSSOverrideEntitlements?
    let signedIn: Bool

    var body: some View {
        if let entitlements, entitlements.hasAnyOverride {
            if entitlements.superResolution {
                Section("Super Resolution") {
                    modelPicker(DLSSOverrides.superResolutionModels, selection: selection(\.srModel))
                    Picker("Upscaling Mode", selection: superResolutionMode) {
                        ForEach(DLSSOverrides.SuperResolutionMode.allCases, id: \.self) { mode in
                            Text(mode.label).tag(mode)
                        }
                    }
                    if overrides.superResolutionMode == .custom {
                        inputResolution
                    }
                }
            }

            if entitlements.frameGeneration {
                let multipliers = entitlements.dynamicMultipliers
                Section {
                    modelPicker(DLSSOverrides.frameGenerationModels, selection: selection(\.fgModel))
                    if let firstMultiplier = multipliers.first {
                        Toggle("Dynamic Frame Generation", isOn: dynamicFrameGeneration(defaultMultiplier: firstMultiplier))
                        if overrides.usesDynamicFrameGeneration {
                            Picker("Max Frame Multiplier", selection: frameMultiplier(multipliers: multipliers,
                                                                                       fallback: firstMultiplier)) {
                                ForEach(multipliers, id: \.self) { multiplier in
                                    Text("\(multiplier)×").tag(multiplier)
                                }
                            }
                        }
                    }
                } header: {
                    Text("Frame Generation")
                } footer: {
                    if multipliers.isEmpty {
                        Text("Dynamic Frame Generation requires an eligible RTX 5080 cloud rig.")
                    }
                }
            }

            if entitlements.rayReconstruction {
                Section("Ray Reconstruction") {
                    modelPicker(DLSSOverrides.rayReconstructionModels, selection: selection(\.rrModel))
                }
            }

            Section {
                Button("Reset to In-Game") { overrides = .init() }
                    .disabled(overrides == .init())
            } footer: {
                Text("Start a new session and enable the matching DLSS feature in the game.")
            }
        } else {
            Section {
                if !signedIn {
                    Text("Sign in to check DLSS availability.")
                } else if entitlements == nil {
                    Text("Waiting for membership details.")
                } else {
                    Text("DLSS overrides are unavailable on your current GeForce NOW membership.")
                }
            }
        }
    }

    private var inputResolution: some View {
        let percentage = Text(Double(overrides.srScale) / 100, format: .percent)
        return VStack(alignment: .leading, spacing: 8) {
            if dynamicTypeSize.isAccessibilitySize {
                Text("Input Resolution").accessibilityHidden(true)
            }
            Stepper(value: selection(\.srScale), in: DLSSOverrides.customScaleRange) {
                if dynamicTypeSize.isAccessibilitySize {
                    percentage.monospacedDigit()
                } else {
                    LabeledContent("Input Resolution") { percentage.monospacedDigit() }
                }
            }
            .accessibilityLabel("Input Resolution")
            .accessibilityValue(percentage)
        }
    }

    private func modelPicker(_ models: [Int], selection: Binding<Int>) -> some View {
        Picker("Model Preset", selection: selection) {
            ForEach(models, id: \.self) { model in
                Text(DLSSOverrides.modelLabel(model)).tag(model)
            }
        }
    }

    private var superResolutionMode: Binding<DLSSOverrides.SuperResolutionMode> {
        Binding(get: { overrides.superResolutionMode }, set: { mode in
            var updated = overrides
            updated.srMode = mode.rawValue
            if mode != .inGame && updated.srModel == 0 { updated.srModel = 1 }
            updated.srScale = mode.fixedScale ?? DLSSOverrides.defaultCustomScale
            overrides = updated
        })
    }

    private func dynamicFrameGeneration(defaultMultiplier: Int) -> Binding<Bool> {
        Binding(get: { overrides.usesDynamicFrameGeneration }, set: { enabled in
            var updated = overrides
            updated.fgMode = enabled ? 1 : 0
            if enabled {
                if updated.fgModel == 0 { updated.fgModel = 1 }
                updated.fgMultiplier = defaultMultiplier
            }
            updated.normalize()
            overrides = updated
        })
    }

    private func frameMultiplier(multipliers: [Int], fallback: Int) -> Binding<Int> {
        Binding(get: { multipliers.contains(overrides.fgMultiplier) ? overrides.fgMultiplier : fallback },
                set: { overrides.fgMultiplier = $0 })
    }

    private func selection(_ keyPath: WritableKeyPath<DLSSOverrides, Int>) -> Binding<Int> {
        Binding(get: { overrides[keyPath: keyPath] }, set: { value in
            var updated = overrides
            updated[keyPath: keyPath] = value
            updated.normalize()
            overrides = updated
        })
    }
}

private extension String {
    var nonEmpty: String? {
        let trimmed = trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}
