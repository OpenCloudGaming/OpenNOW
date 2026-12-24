import Foundation
import SwiftUI
#if canImport(UIKit)
import UIKit
#endif
#if os(iOS)
import PhotosUI
import UniformTypeIdentifiers
#endif

enum SettingsCategory: String, CaseIterable, Hashable, Identifiable {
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
        case .general: return "Privacy, welcome tour, and app data"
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
        case .general: return [.privacy, .appData]
        case .stream: return [.streamQuality, .dlssOverrides, .video, .connection]
        case .input: return [.keyboard, .pointer, .nativeTouch, .touchController, .controller]
        case .interface: return [.appearance, .catalog, .consoleMode, .stats, .streamControls, .sessions]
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
            return ["input", "mouse", "sensitivity", "acceleration", "scroll", "pointer", "keyboard", "layout", "language", "clipboard", "paste", "touch", "native touch", "joystick", "stick", "dead zone", "aim", "controller", "rumble", "haptics", "steam", "trackpad", "gyro", "back buttons", "tutorial", "guide", "replay"]
        case .interface:
            return ["interface", "ui", "accent", "color", "theme", "pack", "translucent", "appearance", "dark mode", "light mode", "cards", "titles", "favorites", "favourites", "pinned", "badge", "store labels", "card size", "launch page", "stats", "hud", "metrics", "position", "afk", "idle", "keep awake", "server selector", "queue", "live activities", "sound", "chime", "ready", "catalog", "wallpaper", "console", "home", "background", "photo", "session report", "counter"]
        case .advanced:
            return ["advanced", "experimental", "l4s", "diagnostics", "debug", "logs", "codec", "probe", "decoder", "decoders", "hardware", "native", "h264", "h265", "hevc", "av1"]
        case .account:
            return ["account", "login", "logout", "sign in", "saved", "provider", "membership", "subscription", "storage", "hours", "play time", "stores", "steam", "epic", "xbox", "sessions", "session history", "history"]
        case .about:
            return ["about", "version", "build", "github", "repository", "developer", "kiefer", "zortos", "thanks", "credits", "contributors", "community", "licence", "license"]
        }
    }

    /// The landing's categories, in order, after the account card (§6.5). Account has its card.
    static let landing: [SettingsCategory] = [.stream, .input, .interface, .general, .advanced, .about]

    static func containing(_ page: SettingsPage) -> SettingsCategory {
        allCases.first { $0.pages.contains(page) } ?? .general
    }

    init(_ route: SettingsRouteTarget) {
        switch route {
        case .account, .sessionHistory: self = .account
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

private extension SettingsPage {
    var category: SettingsCategory { SettingsCategory.containing(self) }

    /// The short name used on a category's tab strip, where the category already gives context.
    var tabTitle: String {
        switch self {
        case .privacy: return String(localized: "Privacy")
        case .appData: return String(localized: "App Data")
        case .streamQuality: return String(localized: "Quality")
        case .dlssOverrides: return String(localized: "DLSS")
        case .video: return String(localized: "Video")
        case .connection: return String(localized: "Connection")
        case .keyboard: return String(localized: "Audio & Keyboard")
        case .pointer: return String(localized: "Mouse")
        case .nativeTouch: return String(localized: "Touch")
        case .touchController: return String(localized: "On-Screen Controller")
        case .controller: return String(localized: "Controller")
        case .appearance: return String(localized: "Appearance")
        case .catalog: return String(localized: "Catalog")
        case .consoleMode: return String(localized: "Console")
        case .stats: return String(localized: "Stats")
        case .streamControls: return String(localized: "Stream Controls")
        case .sessions: return String(localized: "Sessions")
        case .experimental: return String(localized: "Experimental")
        case .diagnostics: return String(localized: "Diagnostics")
        }
    }
}

/// Settings screens that are neither a category nor a page.
private enum SettingsDestination: Hashable {
    /// Account › Session History (`StreamSessionsView`).
    case sessionHistory
}

/// The values Stream › Quality offers (§6.5). Only what the app can request: the plan's frame
/// rates, the bitrate ladder (0 is Auto) and the resolver's aspect ratios.
enum SettingsStreamQualityOptions {
    static let qualities = ["Balanced", "Data Saver", "Quality"]
    static let aspectRatios = StreamSettingsResolver.aspectRatioOptions
    static let bitrates = StreamSettingsResolver.bitrateOptionsMbps

    /// Every frame rate some plan streams at.
    static let allFrameRates = [30, 60, 90, 120]

    /// Ultimate streams at up to 120 fps; every other plan at 30 or 60.
    static func frameRates(membershipTier: String?) -> [Int] {
        StreamSettingsResolver.plan(for: membershipTier) >= .ultimate ? allFrameRates : allFrameRates.filter { $0 <= 60 }
    }

    static func bitrateLabel(_ value: Int) -> String {
        value == 0 ? "Auto" : "\(value) Mbps"
    }

    /// "Auto", then every resolution for the aspect ratio; ones above the plan stay listed,
    /// disabled, labelled by `label` (the choice and whether the plan has it).
    static func resolutionOptions(
        aspectRatio: String,
        membershipTier: String?,
        label: (StreamSettingsResolver.StreamResolutionChoice, Bool) -> String = SettingsStreamQualityOptions.resolutionLabel(_:available:)
    ) -> [OpenNOWOption<String>] {
        [OpenNOWOption(value: "Auto", label: "Auto")]
            + StreamSettingsResolver.choices(forAspectRatio: aspectRatio).map { choice in
                let available = StreamSettingsResolver.isResolutionAvailable(choice, membershipTier: membershipTier)
                return OpenNOWOption(value: choice.value, label: label(choice, available), isEnabled: available)
            }
    }

    /// A resolution, with the plan it needs when the account's plan does not have it.
    static func resolutionLabel(_ choice: StreamSettingsResolver.StreamResolutionChoice, available: Bool) -> String {
        guard !available, let plan = choice.requiredPlan.label else { return choice.label }
        return "\(choice.label) · \(plan)"
    }
}

struct SettingsView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.openNowTheme) private var theme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.openNowSearchRequest) private var searchRequest
    @Environment(\.openNowTabReselection) private var reselection
    @AppStorage("OpenNOW.iOS.setupCompletedVersion") private var setupCompletedVersion = 0
    @Environment(\.openURL) private var openURL
    // Use the same type-erased path storage as the surrounding tab/split-view
    // navigation. A typed array can trap when SwiftUI compares column paths.
    @State private var path = NavigationPath()
    /// The wide layout's own stack: it has no category pages to push, only Session History.
    @State private var widePath = NavigationPath()
    @FocusState private var searchFocused: Bool
    /// The pill's Search asked for the field; cleared once it has focus or something else intervenes.
    @State private var pendingSearchFocus = false
    /// The category shown in the wide layout's content pane: the one console Settings shows too
    /// when the shell shares it (`openNowSettingsCategory`), so switching modes keeps the page.
    @State private var localCategory: SettingsCategory = .stream
    @Environment(\.openNowSettingsCategory) private var sharedCategory
    private var selectedCategory: SettingsCategory {
        get { sharedCategory?.wrappedValue ?? localCategory }
        nonmutating set {
            if let sharedCategory { sharedCategory.wrappedValue = newValue } else { localCategory = newValue }
        }
    }
    /// The tab last opened in each category, so switching categories does not lose your place.
    @State private var selectedPages: [SettingsCategory: SettingsPage] = [:]
    @State private var bugReportDeck: BugReportPreflightDeck?
    @State private var searchText = ""
    @State private var showingResetConfirmation = false
    @State private var showingResetAppConfirmation = false
    @State private var showingSignOutAllConfirmation = false
    @State private var showingTouchLayoutResetConfirmation = false
    @State private var showingControllerSkinSuggestion = false
    @State private var showingSessionProxyWarning = false
    @State private var showingAddAccountProvider = false
    @State private var connectorPendingDisconnect: AccountConnector?
    @FocusState private var proxyFieldFocused: Bool
    /// Console Settings' rows pane shows this category's pages (`ConsoleSettingsView`); nil is
    /// touch Settings.
    private let consoleCategory: SettingsCategory?
    @Environment(\.consoleSettings) private var consoleContext
    #if os(iOS)
    @State private var selectedCatalogWallpaperItem: PhotosPickerItem?
    @State private var catalogWallpaperImportInProgress = false
    @State private var catalogWallpaperImportError: String?
    @State private var diagnosticsDocument = DiagnosticsTextDocument(text: "")
    @State private var diagnosticsExportInProgress = false
    @State private var showingDiagnosticsExporter = false
    @State private var diagnosticsExportError: String?
    @State private var diagnosticsExportStatus: String?
    #endif

    init(consoleCategory: SettingsCategory? = nil) {
        self.consoleCategory = consoleCategory
    }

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
        Group {
            if let consoleCategory {
                consoleRows(consoleCategory)
            } else {
                GeometryReader { proxy in
                    // Wide enough for two panes: the categories stay on the left and the open
                    // one's pages fill the right, so nothing sits behind a second tap.
                    if usesWideLayout(width: proxy.size.width) {
                        wideLayout
                    } else {
                        stackLayout
                    }
                }
            }
        }
        // In console Settings the controller waits while a system sheet from here is up.
        .onChangeCompat(of: systemSheetPresented) { presented in
            consoleContext?.model.holdsControllerInput = presented
        }
        .onChangeCompat(of: store.pendingSettingsRoute) { route in
            guard let route else { return }
            open(route)
        }
        // A route can arrive before this tab has ever been shown, e.g. from the header's
        // profile chip; then there was no change to observe, so take it on appearing.
        .onAppear {
            if let route = store.pendingSettingsRoute { open(route) }
        }
        .onChangeCompat(of: searchRequest) { _ in
            path = NavigationPath()
            widePath = NavigationPath()
            pendingSearchFocus = true
            focusPendingSearch(attemptsLeft: Self.searchFocusAttempts)
        }
        .confirmationDialog("Reset settings?", isPresented: $showingResetConfirmation, titleVisibility: .visible) {
            Button("Reset Global Settings Only", role: .destructive) {
                store.resetSettings(includingGameStreamOverrides: false)
            }
            Button("Reset Global and Per-Game Settings", role: .destructive) {
                store.resetSettings(includingGameStreamOverrides: true)
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Games with their own stream settings keep them unless you also reset per-game settings.")
        }
        .confirmationDialog("Reset app?", isPresented: $showingResetAppConfirmation, titleVisibility: .visible) {
            Button("Reset App", role: .destructive) {
                store.resetApp()
                setupCompletedVersion = 0
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This clears local settings, saved accounts, launch choices, favorites, session state, and cached images on this device.")
        }
        .confirmationDialog("Sign out all accounts?", isPresented: $showingSignOutAllConfirmation, titleVisibility: .visible) {
            Button("Sign Out All Accounts", role: .destructive) {
                store.signOutAll()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This removes every saved GeForce NOW account from this device.")
        }
        .sheet(isPresented: $showingAddAccountProvider) {
            ProviderChooserSheet(
                selectedProviderId: store.settings.selectedProviderIdpId,
                onContinue: { provider in
                    store.selectProvider(provider)
                    Task { await store.signIn(forceAccountSelection: true) }
                }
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
            Text("This removes the linked account from GeForce NOW. You can connect it again later.")
        }
        .confirmationDialog("Reset default touch layout?", isPresented: $showingTouchLayoutResetConfirmation, titleVisibility: .visible) {
            Button("Reset Layout", role: .destructive) {
                store.settings.resetDefaultTouchLayout()
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("This restores default sizes, opacity, positions, and padding. Game-specific layouts and touch input choices are kept.")
        }
        .confirmationDialog("Enable session proxy?", isPresented: $showingSessionProxyWarning, titleVisibility: .visible) {
            Button("Enable Proxy") { store.settings.sessionProxyEnabled = true }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Use only a proxy you trust. It handles session requests and may receive sensitive account information. An incorrect address can prevent games from starting.")
        }
        .onChangeCompat(of: store.settings) { _ in
            store.persistSettings()
        }
        .onChangeCompat(of: store.settings.queueLiveActivitiesEnabled) { _ in
            store.refreshTrackedSessionSurface()
        }
        .onAppear {
            enforceAvailableResolution()
            enforceAvailableFPS()
            enforceAvailableHDR()
            enforceAvailableCodec()
            applyMetalFXQualityPreset()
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
        .onChangeCompat(of: currentMembershipTier ?? "") { _ in
            enforceAvailableResolution()
            enforceAvailableFPS()
            enforceAvailableHDR()
            applyMetalFXQualityPreset()
        }
        .task {
            await store.refreshAccountConnectors()
        }
        // Presented from the stack root so both entry points — About and Advanced — reach it.
        .sheet(item: $bugReportDeck) { deck in
            BugReportView(deck: deck) { draft in
                await store.submitBugReport(draft, deck: deck)
            }
            .environmentObject(store)
        }
    }

    private static let wideLayoutMinimumWidth: CGFloat = 700

    /// The split view's detail column first lays this view out at zero width. A route taken
    /// then would push onto the narrow stack, which the column adopts and keeps showing (with
    /// the reader still at zero), so until there is a width the size class decides.
    private func usesWideLayout(width: CGFloat) -> Bool {
        width > 0 ? width >= Self.wideLayoutMinimumWidth : horizontalSizeClass == .regular
    }
    /// The wide layout's category rail (§6.5).
    private static let wideRailWidth: CGFloat = 272

    private func open(_ route: SettingsRouteTarget) {
        // Search filters the category list, so an inbound route has to clear it or the
        // destination the caller asked for may not be reachable.
        searchText = ""
        searchFocused = false
        pendingSearchFocus = false
        selectedCategory = SettingsCategory(route)
        if let consoleContext {
            // Console Settings shows the route's section; Session History is its subpage.
            if route == .sessionHistory { openSessionHistoryInConsole(consoleContext) }
        } else if route == .sessionHistory {
            path = NavigationPath()
            path.append(SettingsCategory.account)
            path.append(SettingsDestination.sessionHistory)
            widePath = NavigationPath([SettingsDestination.sessionHistory])
        } else {
            path = NavigationPath([SettingsCategory(route)])
            widePath = NavigationPath()
        }
        store.pendingSettingsRoute = nil
    }

    private var sessionHistoryPage: some View {
        StreamSessionsView(history: store.sessionHistory)
    }

    private func openSessionHistoryInConsole(_ context: ConsoleSettingsContext) {
        context.model.openSubpage(title: "Session History", navigator: context.navigator) {
            AnyView(sessionHistoryPage)
        }
    }

    /// A system sheet Settings presents: Report a Problem, Add Account, or the log export.
    private var systemSheetPresented: Bool {
        #if os(iOS)
        bugReportDeck != nil || showingAddAccountProvider || showingDiagnosticsExporter
        #else
        bugReportDeck != nil || showingAddAccountProvider
        #endif
    }

    // MARK: Console rows

    /// Console Settings' rows (§5.6): the category's pages and its own sections, as the wide
    /// layout lists them, in console row styles; `ConsoleSettingsView` scrolls them.
    private func consoleRows(_ category: SettingsCategory) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            ForEach(category.pages) { page in
                settingsPageContent(for: page)
            }
            settingsDetailContent(for: category)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .font(.openNow.body)
        .foregroundStyle(theme.label)
        .tint(theme.focus)
        .consoleSettingsRowStyles()
        .environment(\.settingsUsesWideLayout, true)
    }

    /// Settings' confirmations. Touch Settings asks with the system dialog; console Settings asks
    /// with the same words in a side sheet the controller can answer.
    private enum SettingsConfirmation {
        case resetSettings
        case resetApp
        case signOutAll
        case disconnect(AccountConnector)
        case resetTouchLayout
        case enableProxy
    }

    private func ask(_ confirmation: SettingsConfirmation) {
        guard let model = consoleContext?.model else {
            switch confirmation {
            case .resetSettings: showingResetConfirmation = true
            case .resetApp: showingResetAppConfirmation = true
            case .signOutAll: showingSignOutAllConfirmation = true
            case .disconnect(let connector): connectorPendingDisconnect = connector
            case .resetTouchLayout: showingTouchLayoutResetConfirmation = true
            case .enableProxy: showingSessionProxyWarning = true
            }
            return
        }
        let store = store
        let question: ConsoleSettingsModel.Confirmation
        switch confirmation {
        case .resetSettings:
            question = .init(title: String(localized: "Reset settings?"),
                             message: String(localized: "Games with their own stream settings keep them unless you also reset per-game settings."),
                             actionTitle: String(localized: "Reset Global Settings Only"),
                             action: { store.resetSettings(includingGameStreamOverrides: false) },
                             secondaryActionTitle: String(localized: "Reset Global and Per-Game Settings"),
                             secondaryAction: { store.resetSettings(includingGameStreamOverrides: true) })
        case .resetApp:
            question = .init(title: "Reset app?",
                             message: "This clears local settings, saved accounts, launch choices, favorites, session state, and cached images on this device.",
                             actionTitle: "Reset App") {
                store.resetApp()
                setupCompletedVersion = 0
            }
        case .signOutAll:
            question = .init(title: "Sign out all accounts?",
                             message: "This removes every saved GeForce NOW account from this device.",
                             actionTitle: "Sign Out All Accounts") { store.signOutAll() }
        case .disconnect(let connector):
            question = .init(title: "Disconnect account?",
                             message: "This removes the linked account from GeForce NOW. You can connect it again later.",
                             actionTitle: "Disconnect") {
                Task { await store.disconnectAccountConnector(connector) }
            }
        case .resetTouchLayout:
            question = .init(title: "Reset default touch layout?",
                             message: "This restores default sizes, opacity, positions, and padding. Game-specific layouts and touch input choices are kept.",
                             actionTitle: "Reset Layout") { store.settings.resetDefaultTouchLayout() }
        case .enableProxy:
            question = .init(title: "Enable session proxy?",
                             message: "Use only a proxy you trust. It handles session requests and may receive sensitive account information. An incorrect address can prevent games from starting.",
                             actionTitle: "Enable Proxy", isDestructive: false) { store.settings.sessionProxyEnabled = true }
        }
        model.presentConfirmation(question)
    }

    // MARK: Stack layout (compact)

    /// The landing (§6.5): the search field, the account card, then the categories as neutral
    /// list rows; a category opens as one form whose pages are tabs along the top.
    private var stackLayout: some View {
        NavigationStack(path: $path) {
            ScrollViewReader { proxy in
                ScrollView {
                    VStack(alignment: .leading, spacing: 16) {
                        Color.clear.frame(height: 0).id(OpenNOWScrollTop.id).padding(.bottom, -16)
                        OpenNOWSearchField(text: $searchText, prompt: "Search settings", focus: $searchFocused)
                        landingContent
                    }
                    .padding(.horizontal, OpenNOWSpacing.gutter(horizontalSizeClass))
                    .padding(.top, 8)
                    .padding(.bottom, 24)
                    // A centred column in landscape (§4.4).
                    .frame(maxWidth: 640)
                    .frame(maxWidth: .infinity)
                }
                .scrollDismissesKeyboard(.interactively)
                .onChangeCompat(of: reselection) { _ in
                    // A second tap on Settings goes back to the landing, then to its top.
                    if path.isEmpty {
                        OpenNOWScrollTop.scroll(proxy)
                    } else {
                        path = NavigationPath()
                    }
                }
            }
            .background(theme.shell.ignoresSafeArea())
            .openNowRootPageHeader("Settings")
            .navigationDestination(for: SettingsDestination.self) { _ in sessionHistoryPage }
            .navigationDestination(for: SettingsCategory.self) { category in
                categoryDetail(category)
                    .navigationTitle(category.title)
                    .navigationBarTitleDisplayMode(.inline)
            }
            .navigationDestination(for: SettingsPage.self) { page in
                SettingsForm {
                    settingsPageContent(for: page)
                }
                .navigationTitle(page.title)
                .navigationBarTitleDisplayMode(.inline)
            }
        }
    }

    @ViewBuilder
    private var landingContent: some View {
        if accountLandingVisible {
            SettingsAccountCard(summary: OpenNOWProfileSummary(store: store), detail: accountLandingDetail) {
                path.append(SettingsCategory.account)
            }
        }
        if isSearching {
            let results = searchResultRows
            if results.isEmpty {
                if !accountLandingVisible {
                    noSearchResults
                }
            } else {
                settingsRowPanel(results) { row in
                    OpenNOWListRow(title: row.title, summary: row.summary, systemImage: row.systemImage) {
                        switch row.target {
                        case .page(let page): path.append(page)
                        case .category(let category): path.append(category)
                        }
                    }
                }
            }
        } else {
            settingsRowPanel(SettingsCategory.landing) { category in
                OpenNOWListRow(title: category.title, summary: category.summary, systemImage: category.symbolName) {
                    path.append(category)
                }
            }
        }
    }

    /// Rows in one panel with inset dividers between them, as desktop groups its settings.
    private func settingsRowPanel<Item: Identifiable, Row: View>(
        _ items: [Item],
        @ViewBuilder row: @escaping (Item) -> Row
    ) -> some View {
        VStack(spacing: 0) {
            ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                if index > 0 {
                    OpenNOWRowDivider()
                }
                row(item)
            }
        }
        .padding(4)
        .settingsPanel()
    }

    /// A search result on the landing: a page, or a category with no pages (About).
    private struct SearchResultRow: Identifiable {
        enum Target {
            case page(SettingsPage)
            case category(SettingsCategory)
        }

        let id: String
        let title: String
        let summary: String
        let systemImage: String
        let target: Target
    }

    private var searchResultRows: [SearchResultRow] {
        var rows = matchingPages.map { page in
            SearchResultRow(id: "page-\(page.id)", title: page.title,
                            summary: "\(page.category.title) · \(page.summary)",
                            systemImage: page.category.symbolName, target: .page(page))
        }
        if SettingsCategory.about.matches(searchText) {
            rows.append(SearchResultRow(id: "category-about", title: SettingsCategory.about.title,
                                        summary: SettingsCategory.about.summary,
                                        systemImage: SettingsCategory.about.symbolName, target: .category(.about)))
        }
        return rows
    }

    /// Everything in a category on one screen: its pages are tabs along the top instead of a
    /// second list to drill through.
    private func categoryDetail(_ category: SettingsCategory) -> some View {
        let page = selectedPage(in: category)
        return SettingsForm {
            if let page {
                settingsPageContent(for: page)
            }
            settingsDetailContent(for: category)
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            if category.pages.count > 1, let page {
                settingsPageTabs(category.pages, selected: page) { selectedPages[category] = $0 }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(theme.shell.ignoresSafeArea(edges: .horizontal))
                    .overlay(alignment: .bottom) {
                        theme.seamSoft.frame(height: 1).accessibilityHidden(true)
                    }
            }
        }
    }

    private func selectedPage(in category: SettingsCategory) -> SettingsPage? {
        if let page = selectedPages[category], category.pages.contains(page) { return page }
        return category.pages.first
    }

    private func settingsPageTabs(
        _ pages: [SettingsPage],
        selected: SettingsPage,
        onSelect: @escaping (SettingsPage) -> Void
    ) -> some View {
        ScrollViewReader { proxy in
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 8) {
                    ForEach(pages) { page in
                        OpenNOWChip(page.tabTitle, isSelected: page == selected) {
                            onSelect(page)
                        }
                        .id(page)
                        .accessibilityLabel(page.title)
                        .accessibilityHint(page.summary)
                    }
                }
                .padding(.horizontal, OpenNOWSpacing.gutter(horizontalSizeClass))
                .padding(.vertical, 6)
            }
            .onChangeCompat(of: selected) { page in
                withAnimation { proxy.scrollTo(page, anchor: .center) }
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Pages")
    }

    // MARK: Wide layout (two panes)

    /// One navigation stack for the whole screen. On iPad this view is the detail column of the
    /// app's split view, which adopts a root stack as its own; a second stack nested inside it
    /// draws its bar over part of the column and its title across all of it.
    ///
    /// Two panes, as desktop Settings (§6.5): a 272 pt rail with the search field, the account
    /// card and the categories, and the open category's pages as sections beside it.
    private var wideLayout: some View {
        NavigationStack(path: $widePath) {
            HStack(spacing: 0) {
                wideRail
                    .frame(width: Self.wideRailWidth)
                theme.seamSoft
                    .frame(width: 1)
                    .ignoresSafeArea(edges: .bottom)
                    .accessibilityHidden(true)
                wideContent
                    .frame(maxWidth: .infinity)
            }
            .background(theme.shell.ignoresSafeArea())
            // The stack's title stays the open category, which is what a pushed page goes back
            // to; the bar itself names the screen, because the rail already names the category.
            .openNowRootPageHeader("Settings", navigationTitle: selectedCategory.title)
            .navigationDestination(for: SettingsDestination.self) { _ in sessionHistoryPage }
            .onChangeCompat(of: reselection) { _ in widePath = NavigationPath() }
        }
        .environment(\.settingsUsesWideLayout, true)
    }

    /// Tries 0.1 s apart, about 0.8 s in all: enough to outlast a pop back to the landing.
    private static let searchFocusAttempts = 8

    /// Focuses the search field for the pill's Search. Focus asked for while a pushed page is
    /// still popping is dropped, because the landing's field cannot take it until the pop has
    /// finished, so keep asking until it holds, the tries run out, or a route or push intervenes.
    private func focusPendingSearch(attemptsLeft: Int) {
        guard pendingSearchFocus, path.isEmpty, widePath.isEmpty, attemptsLeft > 0 else {
            pendingSearchFocus = false
            return
        }
        DispatchQueue.main.async {
            searchFocused = true
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.1) {
                if searchFocused {
                    pendingSearchFocus = false
                } else {
                    focusPendingSearch(attemptsLeft: attemptsLeft - 1)
                }
            }
        }
    }

    /// Picking a category is leaving search: clear the query and put the keyboard away.
    private func endWideSearch() {
        searchText = ""
        searchFocused = false
    }

    private var wideRail: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 8) {
                OpenNOWSearchField(text: $searchText, prompt: "Search settings", focus: $searchFocused)
                    .padding(.bottom, 4)
                // While searching, the pane shows results from every category, so none is "open".
                SettingsAccountCard(summary: OpenNOWProfileSummary(store: store), detail: accountLandingDetail,
                                    compact: true, isSelected: !isSearching && selectedCategory == .account) {
                    endWideSearch()
                    selectedCategory = .account
                }
                ForEach(SettingsCategory.landing) { category in
                    OpenNOWListRow(title: category.title, summary: category.summary,
                                   systemImage: category.symbolName, accessory: .none,
                                   isSelected: !isSearching && selectedCategory == category) {
                        endWideSearch()
                        selectedCategory = category
                    }
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 12)
        }
        .scrollDismissesKeyboard(.interactively)
    }

    private var wideContent: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 3) {
                Text(isSearching ? "Search Results" : selectedCategory.title)
                    .font(.openNow.sheetTitle)
                    .tracking(OpenNOWTracking.sheetTitle)
                    .foregroundStyle(theme.label)
                    .accessibilityAddTraits(.isHeader)
                Text(isSearching ? "Matching settings from every category" : selectedCategory.summary)
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }
            .padding(.horizontal, 20)
            .padding(.top, 16)
            .padding(.bottom, 4)

            SettingsForm {
                if isSearching {
                    ForEach(matchingPages) { page in
                        settingsPageContent(for: page)
                    }
                    if accountLandingVisible {
                        settingsDetailContent(for: .account)
                    }
                    if SettingsCategory.about.matches(searchText) {
                        settingsDetailContent(for: .about)
                    }
                } else {
                    ForEach(selectedCategory.pages) { page in
                        settingsPageContent(for: page)
                    }
                    settingsDetailContent(for: selectedCategory)
                }
            }
        }
        .overlay {
            if isSearching && matchingPages.isEmpty && !accountLandingVisible
                && !SettingsCategory.about.matches(searchText) {
                noSearchResults
            }
        }
        // Fresh per category or query, so the pane opens scrolled to its top.
        .id(isSearching ? "search" : selectedCategory.id)
    }

    private var noSearchResults: some View {
        OpenNOWUnavailableView("No Settings Found", systemImage: "magnifyingglass") {
            Text("Try another search.")
        }
    }

    // MARK: Landing data

    private var isSearching: Bool {
        !searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var matchingPages: [SettingsPage] {
        SettingsPage.allCases.filter { $0.matches(searchText) }
    }

    @ViewBuilder
    private func settingsDetailContent(for category: SettingsCategory) -> some View {
        switch category {
        case .input:
            inputTutorialSection
        case .account:
            sessionHistorySection
            savedAccountsSection
            accountActionsSection
            playTimeSection
            storageAddonSection
            accountConnectorsSection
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
        case .privacy:
            privacySection
        case .appData:
            dataSection
            inputTutorialSection
        case .streamQuality:
            streamQualitySection
        case .dlssOverrides:
            dlssOverridesSection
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
        case .consoleMode:
            interfaceConsoleModeSections
        case .stats:
            interfaceStatsSection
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

    /// Moved here from the old Sessions tab (§3): what this device has recorded about its streams.
    private var sessionHistorySection: some View {
        Section {
            SettingsSessionHistoryRow(
                openInStack: { path.append(SettingsDestination.sessionHistory) },
                openInWideLayout: { widePath.append(SettingsDestination.sessionHistory) },
                openInConsole: { if let consoleContext { openSessionHistoryInConsole(consoleContext) } }
            )
            .listRowInsets(EdgeInsets(top: 4, leading: 4, bottom: 4, trailing: 4))
        }
    }

    private var savedAccountsSection: some View {
        Section {
            if accountRows.isEmpty {
                Text("No saved accounts on this device.")
                    .foregroundStyle(theme.textMuted)
            } else {
                ForEach(accountRows) { account in
                    savedAccountRow(account)
                }
            }
        } header: {
            SettingsPageHeader("Saved Accounts")
        } footer: {
            SettingsFooter {
                Text("Switching accounts updates launches, library sync, cloud storage, and store connections.")
            }
        }
    }

    private var accountActionsSection: some View {
        Section {
            // No spacing or spacer beside the button unless the progress shows, so console
            // Settings' row runs the full width as every other row does.
            HStack(spacing: 0) {
                Button {
                    showingAddAccountProvider = true
                } label: {
                    Label("Add Account", systemImage: "person.badge.plus")
                }
                .disabled(store.isAuthenticating)

                if store.isAuthenticating {
                    Spacer()
                    HStack(spacing: 8) {
                        ProgressView()
                        Text("Waiting for NVIDIA")
                            .font(.openNow.caption)
                            .foregroundStyle(theme.textMuted)
                    }
                }
            }

            if store.isAuthenticating {
                Text("Take your time completing sign-in. OpenNOW will wait up to five minutes for NVIDIA to return to the app.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }

            if let error = store.authError ?? store.accountError, !error.isEmpty {
                Label(error, systemImage: "exclamationmark.triangle.fill")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.dangerText)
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
                    ask(.signOutAll)
                } label: {
                    Label("Sign Out All Accounts", systemImage: "person.2.slash")
                }
            }
        } header: {
            SettingsPageHeader("Account Actions")
        }
    }

    private var storageAddonSection: some View {
        Section {
            if let storage = store.subscription?.storageAddon {
                if let size = storage.sizeGb {
                    LabeledContent("Total", value: formatStorageGb(size))
                }
                if let used = storage.usedGb {
                    LabeledContent("Used", value: formatStorageGb(used))
                }
                if let size = storage.sizeGb, let used = storage.usedGb {
                    LabeledContent("Available", value: formatStorageGb(max(size - used, 0)))
                }
                if let usage = storage.usageFraction {
                    VStack(alignment: .leading, spacing: 6) {
                        HStack {
                            Text("Storage usage")
                            Spacer()
                            Text(formatStoragePercent(usage))
                                .foregroundStyle(theme.textMuted)
                        }
                        ProgressView(value: usage)
                            .tint(storageUsageTint(usage))
                    }
                }
                if let region = storage.regionName, !region.isEmpty {
                    LabeledContent("Location", value: region)
                }
                Text("Storage purchases and changes are managed outside OpenNOW in your GeForce NOW account.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            } else {
                Text("No persistent storage add-on is active for this account.")
                    .foregroundStyle(theme.textMuted)
            }
        } header: {
            SettingsPageHeader("Cloud Storage")
        }
    }

    private var playTimeSection: some View {
        Section {
            LabeledContent("Membership", value: currentMembershipTier ?? "Unknown")
            LabeledContent("Session Limit", value: sessionLimitDescription)
            if let subscription = store.subscription, subscription.totalHours > 0 {
                LabeledContent("Monthly Allowance", value: hoursLabel(subscription.totalHours))
                LabeledContent("Monthly Remaining", value: hoursLabel(subscription.remainingHours))
                ProgressView(
                    value: min(max(subscription.totalHours - subscription.remainingHours, 0), subscription.totalHours),
                    total: subscription.totalHours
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
        } header: {
            SettingsPageHeader("Play Time")
        }
    }

    private var accountConnectorsSection: some View {
        Section {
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
                    Text("Refresh to load supported store connections for this account.")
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
                                .font(.openNow.rowTitle)
                            Text(connectorStatusText(connector))
                                .font(.openNow.caption)
                                .foregroundStyle(theme.textMuted)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }

                        Spacer(minLength: 8)

                        if store.connectorActionStore == connector.store {
                            ProgressView()
                        } else if connector.isLinked {
                            Button("Disconnect", role: .destructive) {
                                ask(.disconnect(connector))
                            }
                            .settingsInlineButton()
                        } else if connector.supported {
                            Button("Connect") {
                                Task {
                                    await store.connectAccountConnector(connector) { url in
                                        openURL(url)
                                    }
                                }
                            }
                            .settingsInlineButton(prominent: true)
                        }
                    }
                    .padding(.vertical, 3)

                    if connector.canSyncLibrary {
                        Button {
                            Task { await store.syncAccountLibrary(connector) }
                        } label: {
                            Label("Sync \(connector.label) Library", systemImage: "arrow.triangle.2.circlepath")
                        }
                        .disabled(store.connectorActionStore != nil || store.loadingAccountConnectors)
                    }
                }
            }

            if let feedback = store.connectorSyncFeedback {
                Text(feedback.message)
                    .font(.openNow.caption)
                    .foregroundStyle(feedback.failed ? theme.dangerText : theme.textMuted)
            }

            Button {
                Task { await store.refreshAccountConnectors() }
            } label: {
                Label(store.loadingAccountConnectors ? "Refreshing" : "Refresh Connections", systemImage: "arrow.clockwise")
            }
            .disabled(store.loadingAccountConnectors)

            Link(destination: store.accountHelpURL) {
                Label("Account Help", systemImage: "questionmark.circle")
            }
        } header: {
            SettingsPageHeader("Game Store Connections")
        }
    }

    // MARK: Stream

    /// Stream › Quality (§6.5), as inline controls with the values the app can actually request:
    /// preset tiles, the aspect ratio menu, a resolution stepper, the plan's frame rates, quality,
    /// the bitrate ladder and Stretch to Fill. HDR, codec and colour stay on the Video page.
    private var streamQualitySection: some View {
        Section {
            VStack(alignment: .leading, spacing: 12) {
                OpenNOWSettingLabel("Preset")
                // Not lazy: console focus needs every tile laid out, scrolled into view or not.
                let columns = horizontalSizeClass == .regular ? 2 : 1
                let presets = StreamPreset.allCases
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(Array(stride(from: 0, to: presets.count, by: columns)), id: \.self) { start in
                        HStack(alignment: .top, spacing: 8) {
                            ForEach(presets[start..<min(start + columns, presets.count)]) { preset in
                                OpenNOWChoiceTile(title: preset.label, detail: preset.detail,
                                                  isSelected: store.settings.streamPreset == preset) {
                                    streamPresetBinding.wrappedValue = preset
                                }
                            }
                            if start + columns > presets.count {
                                Color.clear.frame(maxWidth: .infinity, maxHeight: 0)
                            }
                        }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Preset")
            }
            .padding(.vertical, 6)

            LabeledContent {
                OpenNOWValuePill(value: store.settings.preferredAspectRatio, accessibilityLabel: "Aspect Ratio") {
                    Picker("Aspect Ratio", selection: customStreamBinding(\.preferredAspectRatio)) {
                        ForEach(SettingsStreamQualityOptions.aspectRatios, id: \.self) { value in
                            Text(value).tag(value)
                        }
                    }
                }
                .consoleSettingsOptions(title: "Aspect Ratio", selection: customStreamBinding(\.preferredAspectRatio),
                                        options: SettingsStreamQualityOptions.aspectRatios.map { OpenNOWOption(value: $0, label: $0) })
            } label: {
                OpenNOWSettingLabel("Aspect Ratio")
            }

            LabeledContent {
                OpenNOWStepper(selection: streamResolutionBinding, options: resolutionOptions,
                               accessibilityLabel: "Resolution")
            } label: {
                OpenNOWSettingLabel("Resolution")
            }

            LabeledContent {
                OpenNOWSegmented(selection: customStreamBinding(\.preferredFPS),
                                 options: fpsValues.map { OpenNOWOption(value: $0, label: "\($0)") },
                                 accessibilityLabel: "Frame Rate, frames per second")
            } label: {
                OpenNOWSettingLabel("Frame Rate")
            }

            LabeledContent {
                OpenNOWSegmented(selection: customStreamBinding(\.preferredQuality),
                                 options: SettingsStreamQualityOptions.qualities.map { OpenNOWOption(value: $0, label: $0) },
                                 accessibilityLabel: "Quality")
            } label: {
                OpenNOWSettingLabel("Quality")
            }

            LabeledContent {
                OpenNOWSlider(value: maxBitrateBinding,
                              steps: SettingsStreamQualityOptions.bitrates.map(Double.init),
                              accessibilityLabel: "Max Bitrate") { value in
                    SettingsStreamQualityOptions.bitrateLabel(Int(value.rounded()))
                }
                .frame(minWidth: Self.sliderMinimumWidth)
            } label: {
                OpenNOWSettingLabel("Max Bitrate")
            }
            .settingsWideControlRow()

            Toggle("Stretch to Fill", isOn: $store.settings.streamerPreferences.stretchStreamToFill)
        } header: {
            SettingsPageHeader("Quality")
        } footer: {
            SettingsFooter {
                VStack(alignment: .leading, spacing: 4) {
                    Text(store.settings.streamPreset.detail)
                    Text("Streaming at \(headerSummary) uses about \(dataUsageEstimate).")
                    Text("Resolutions above your plan stay visible but cannot be selected.")
                }
            }
        }
    }

    /// "Auto", then every resolution for the aspect ratio; ones above the plan stay listed,
    /// disabled, with the plan they need, and the stepper's chevrons skip them.
    private var resolutionOptions: [OpenNOWOption<String>] {
        SettingsStreamQualityOptions.resolutionOptions(aspectRatio: store.settings.preferredAspectRatio,
                                                       membershipTier: currentMembershipTier) { choice, available in
            resolutionLabel(for: choice, available: available)
        }
    }

    private var maxBitrateBinding: Binding<Double> {
        let bitrate = customStreamBinding(\.maxBitrateMbps)
        return Binding(get: { Double(bitrate.wrappedValue) }, set: { bitrate.wrappedValue = Int($0.rounded()) })
    }

    /// A slider beside its label (regular width) needs room to be dragged.
    private static let sliderMinimumWidth: CGFloat = 200

    private var streamVideoSection: some View {
        Section {
            OpenNOWSettingsPicker("Codec", selection: codecSelectionBinding,
                                  options: codecValues.map { OpenNOWOption(value: $0, label: $0) },
                                  presentation: .segmented)

            // "Experimental" moves from the 4:4:4 option to the row, so the three options fit as
            // segments. A saved 4:4:4 stays enabled, so it still shows as selected.
            OpenNOWSettingsPicker("Color", description: "4:4:4 is experimental.", selection: streamColorBinding,
                                  options: [StreamColorQuality.eightBit420, .tenBit420, .tenBit444].map { color in
                                      OpenNOWOption(value: color.rawValue, label: color.label,
                                                    isEnabled: color != .tenBit444 || store.settings.experimentalNativeNVSTEnabled
                                                        || streamColorBinding.wrappedValue == color.rawValue)
                                  },
                                  presentation: .segmented)

            Toggle("HDR", isOn: streamHDRBinding)
                .disabled(!hdrAvailable)

            Text("Selecting 8-bit turns HDR off. Color and HDR changes apply to a new session; resuming keeps the host's existing format.")
                .font(.openNow.caption).foregroundStyle(theme.textMuted)

            if store.settings.experimentalNativeNVSTEnabled || store.settings.preferredColorQuality == StreamColorQuality.tenBit444.rawValue {
                Text("4:4:4 uses H.265 and the native receiver. Enable HDR separately. The host and device must support 10-bit 4:4:4; unsupported or downgraded streams report an error. The Color status shows the received output.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }

            if NativeStreamVideoCodec.normalized(store.settings.preferredCodec) == .h264 {
                Text("H.264 streams use 8-bit SDR. Select H.265 or AV1 for 10-bit HDR.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }

            Toggle("Metal 4 Rendering", isOn: $store.settings.metal4Enabled)
            Text("Opt in to Metal 4 on supported devices running iOS 26 or later. Off uses compatible Metal rendering; HDR and MetalFX remain available.")
                .font(.openNow.caption).foregroundStyle(theme.textMuted)

            Toggle("Even Frame Pacing", isOn: $store.settings.evenFramePacing)
            Text("On a 120 Hz screen, holds each frame of a slower stream for the same time, which can add up to one screen refresh of delay. Off shows every frame as soon as it arrives.")
                .font(.openNow.caption).foregroundStyle(theme.textMuted)

            Toggle("MetalFX Upscaling", isOn: $store.settings.metalFXUpscalingEnabled)
            if store.settings.metalFXUpscalingEnabled {
                OpenNOWSettingsPicker("MetalFX Quality", selection: metalFXQualityBinding,
                                      options: MetalFXQualityPreset.allCases.map { preset in
                                          OpenNOWOption(value: preset, label: metalFXPresetLabel(preset),
                                                        isEnabled: preset == .manual || metalFXChoice(preset) != nil
                                                            || store.settings.metalFXQualityPreset == preset)
                                      },
                                      presentation: .segmented)
                Text(metalFXResolutionSummary)
                    .font(.openNow.caption).foregroundStyle(theme.textMuted)
            }
            Text("Quality preserves more detail; Balanced and Performance request smaller streams to reduce decode work. Presets select the nearest eligible resolution available on your plan. Resolution changes apply to a fresh session. Manual keeps your selected resolution. HDR, codec and FPS stay unchanged.")
                .font(.openNow.caption).foregroundStyle(theme.textMuted)
            Toggle("Stream Sharpening", isOn: $store.settings.streamSharpeningEnabled)

            if store.settings.streamSharpeningEnabled {
                settingsSlider("Sharpness", value: $store.settings.streamSharpeningAmount,
                               range: 0...1, step: 0.05, format: percentLabel)
            }

            LabeledContent("Video Decoder", value: "Native")
        } header: {
            SettingsPageHeader("Video")
        } footer: {
            SettingsFooter {
                VStack(alignment: .leading, spacing: 4) {
                    if !hdrAvailable {
                        Text(hdrUnavailableReason)
                    }
                    Text("Streaming uses the native decoder. Check Codec Diagnostics under Advanced for hardware codec support.")
                }
            }
        }
    }

    private var streamConnectionSection: some View {
        Section {
            OpenNOWSettingsPicker("Region", selection: $store.settings.preferredRegion, options: regionOptions,
                                  presentation: .menu)

            Toggle("Skip Server Selector", isOn: $store.settings.hideServerSelector)

            if #available(iOS 17.0, *) {
                Toggle("Native NVST Receiver (Experimental)", isOn: $store.settings.experimentalNativeNVSTEnabled)
                if store.settings.experimentalNativeNVSTEnabled {
                    Text("Uses a dedicated video receiver and native timing feedback. Start or resume a session after changing this option.")
                        .font(.openNow.caption).foregroundStyle(theme.textMuted)
                }
            }

            Toggle("Session Proxy", isOn: Binding(
                get: { store.settings.sessionProxyEnabled },
                set: { enabled in
                    if enabled {
                        ask(.enableProxy)
                    } else {
                        store.settings.sessionProxyEnabled = false
                    }
                }
            ))

            if store.settings.sessionProxyEnabled {
                TextField("Proxy URL", text: $store.settings.sessionProxyUrl)
                    .textInputAutocapitalization(.never)
                    .keyboardType(.URL)
                    .autocorrectionDisabled()
                    .accessibilityLabel("Session proxy address")
                    .focused($proxyFieldFocused)
                    .consoleSettingsField($proxyFieldFocused)
            }
        } header: {
            SettingsPageHeader("Connection")
        } footer: {
            SettingsFooter {
                Text("A session proxy routes launch requests through a server you control. Leave it off unless you know you need it — a wrong address stops games from starting.")
            }
        }
    }

    /// "Automatic", a region saved but no longer listed, then every listed region.
    private var regionOptions: [OpenNOWOption<String>] {
        var options = [OpenNOWOption(value: "", label: "Automatic")]
        if !store.settings.preferredRegion.isEmpty,
           !store.availableRegions.contains(where: { $0.url == store.settings.preferredRegion }) {
            options.append(OpenNOWOption(value: store.settings.preferredRegion, label: "Saved Region"))
        }
        return options + store.availableRegions.map { OpenNOWOption(value: $0.url, label: $0.name) }
    }

    /// Bitrate in megabits per second converted to the number people are actually billed on.
    private var dataUsageEstimate: String {
        let profile = StreamSettingsResolver.profile(for: store.settings, membershipTier: currentMembershipTier)
        let mbps = store.settings.maxBitrateMbps > 0
            ? Double(store.settings.maxBitrateMbps)
            : Double(profile.maxBitrateKbps) / 1_000
        guard mbps > 0 else { return "an automatic amount of data" }
        let gbPerHour = mbps * 3_600 / 8 / 1_000
        return String(format: "%.1f GB per hour", gbPerHour)
    }

    private var hdrUnavailableReason: String {
        if !StreamSettingsResolver.isHDRAvailable(
            subscription: store.subscription,
            fallbackMembershipTier: store.user?.membershipTier
        ) {
            return "HDR needs an Ultimate membership."
        }
        if NativeStreamCodecProbe.report().capability(for: .h265)?.launchSafe != true {
            return "HDR needs an H.265 stream, and this device cannot decode one safely."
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
            SettingsPageHeader("Audio")
        } footer: {
            SettingsFooter {
                Text("Sets the audio preference for new sessions. You can also mute or unmute the current game from stream controls.")
            }
        }
    }

    private var inputAudioKeyboardSection: some View {
        Section {
            OpenNOWSettingsPicker("Keyboard Layout", selection: $store.settings.keyboardLayout,
                                  options: StreamSettingsResolver.keyboardLayoutOptions.map {
                                      OpenNOWOption(value: $0.value, label: $0.label)
                                  },
                                  presentation: .menu)

            OpenNOWSettingsPicker("Game Language", selection: $store.settings.gameLanguage,
                                  options: StreamSettingsResolver.gameLanguageOptions.map {
                                      OpenNOWOption(value: $0.value, label: $0.label)
                                  },
                                  presentation: .menu)

            Toggle("Paste Into Games", isOn: $store.settings.clipboardPasteEnabled)
            Toggle("Confirm Before Clearing Game Text", isOn: Binding(
                get: { !store.settings.streamKeyboardClearConfirmationDisabled },
                set: { store.settings.streamKeyboardClearConfirmationDisabled = !$0 }
            ))
        } header: {
            SettingsPageHeader("Keyboard")
        } footer: {
            SettingsFooter {
                Text("These defaults apply to new sessions. Paste sends your clipboard to the game as typed text. The Paste button sits beside the stream controls button over the game and lights up when you copy something new. In games, Command works as Ctrl and Control as the Windows key. The keyboard layout has to match the one the game expects, not the one on your device. Clear in the stream keyboard selects all text in the focused game field and deletes it.")
            }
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

            OpenNOWSettingsPicker("Mouse Acceleration", selection: $store.settings.mouseAcceleration,
                                  options: [OpenNOWOption(value: 0, label: "Off"), OpenNOWOption(value: 1, label: "Standard"),
                                            OpenNOWOption(value: 2, label: "High")],
                                  presentation: .segmented)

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
            SettingsPageHeader("Pointer")
        } footer: {
            SettingsFooter {
                Text("Controller mouse mode maps the left stick to the cursor, the right stick to scrolling, A to click and B to right-click. You can also switch it on for a single session from the stream controls.")
            }
        }
    }

    private var inputTouchSection: some View {
        Section {
            #if !os(tvOS)
            OpenNOWSettingsPicker("Touch Mode", selection: $store.settings.touch.nativeTouchMode,
                                  options: NativeTouchMode.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                  presentation: .segmented)

            if StreamSettingsResolver.requiresDesktopColorProvisioning(for: store.settings) {
                Toggle("Native Touch with 4:4:4 (Experimental)",
                       isOn: $store.settings.experimentalDesktop444TouchEnabled)
                Text("Requests native touch with 4:4:4. Choose Always, then start a new session. Host support is unverified. If the host sends 4:2:0, turn this off and start a new session to restore 4:4:4.")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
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
            SettingsPageHeader("Native Touch")
        } footer: {
            SettingsFooter {
                Text("Automatic sends native touch only to games that advertise touchscreen support. Other games use the finger mouse or on-screen controller you enable. Always requests native touch for every game. Session provisioning can require starting a new session.")
            }
        }
    }

    private var inputTouchControllerSection: some View {
        Section {
            #if !os(tvOS)
            Toggle("Touch Controller", isOn: $store.settings.streamerPreferences.touchControllerVisible)

            if store.settings.streamerPreferences.touchControllerVisible {
                OpenNOWSettingsPicker("Preset", selection: $store.settings.touch.controllerPreset,
                                      options: TouchControllerPreset.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .segmented)
                if !store.settings.touch.controllerPreset.supportsControlModeSelection {
                    Text("Virtual sticks")
                        .foregroundStyle(theme.textMuted)
                } else {
                    OpenNOWSettingsPicker("Control layout", selection: $store.settings.touch.controlMode,
                                          options: TouchControlMode.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                          presentation: .segmented)
                }
                if store.settings.touch.controllerPreset.supportsControlModeSelection && store.settings.touch.controlMode == .splitTouchpad {
                    Text("Drag the left half to move and the right half to look.")
                        .font(.openNow.caption).foregroundStyle(theme.textMuted)
                    settingsSlider(
                        "Touchpad Sensitivity",
                        value: $store.settings.touch.touchpadSensitivity,
                        range: 0.5...2,
                        step: 0.05,
                        format: { String(format: "%.0f%%", $0 * 100) }
                    )
                }
                if store.settings.touch.controllerPreset.usesIndependentControls {
                    Text("Outlined controls with separate sticks and stick-click buttons. The center gamepad opens stream controls. Edit the layout to move each control.")
                        .font(.openNow.caption).foregroundStyle(theme.textMuted)
                }
                #if os(iOS) && canImport(WebRTC)
                NativeStreamControllerSkinPreview(settings: store.settings.touch)
                OpenNOWSettingsPicker("Skin", selection: $store.settings.touch.controllerSkin,
                                      options: TouchControllerStyle.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .menu)
                OpenNOWSettingsPicker("Tint", selection: $store.settings.touch.skinTint,
                                      options: TouchControllerTint.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .menu)
                Toggle("Button Labels", isOn: $store.settings.touch.showsButtonLabels)
                settingsSlider(
                    "Button Fill",
                    value: $store.settings.touch.buttonFillOpacity,
                    range: 0...1,
                    step: 0.05,
                    format: { String(format: "%.0f%%", $0 * 100) }
                )
                settingsSlider(
                    "Stick Knob Size",
                    value: $store.settings.touch.stickKnobScale,
                    range: 0.65...1.4,
                    step: 0.05,
                    format: { String(format: "%.0f%%", $0 * 100) }
                )
                #if canImport(FoundationModels)
                if #available(iOS 26.0, *), NativeStreamControllerSkinSuggestion.isAvailable {
                    Button {
                        showingControllerSkinSuggestion = true
                    } label: {
                        Label("Describe a Style", systemImage: "sparkles")
                    }
                    .sheet(isPresented: $showingControllerSkinSuggestion) {
                        NativeStreamControllerSkinSuggestion(settings: $store.settings.touch)
                    }
                }
                #endif
                #endif
                OpenNOWSettingsPicker("Joystick", selection: $store.settings.touch.joystickMode,
                                      options: TouchJoystickMode.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .segmented)
                OpenNOWSettingsPicker("Aim Lock", selection: $store.settings.touch.aimMode,
                                      options: TouchAimMode.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .segmented)
                settingsSlider(
                    "Dead Zone",
                    value: $store.settings.touch.joystickDeadZone,
                    range: 0...0.3,
                    step: 0.01,
                    format: { String(format: "%.0f%%", $0 * 100) }
                )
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
                    ask(.resetTouchLayout)
                }
            }

            #endif
        } header: {
            SettingsPageHeader("On-Screen Controller")
        } footer: {
            SettingsFooter {
                Text("Size and position controls adjust the default layout. Game-specific layouts are kept. To move individual controls while playing, choose Edit Layout in stream controls. Native touch can take priority over the on-screen controller in supported games.")
            }
        }
    }

    #if os(iOS)
    private var inputControllerSection: some View {
        Group {
            Section {
                Toggle("Send Controller Input to Game", isOn: $store.settings.streamerPreferences.physicalControllerPassthrough)
                SettingsSubpageLink(title: "Controller Shortcuts") {
                    NativeStreamControllerShortcutsView(settings: $store.settings)
                } label: {
                    Label("Controller Shortcuts", systemImage: "gamecontroller")
                }
                SettingsSubpageLink(title: "Steam Controller") {
                    SteamControllerSettingsView(settings: $store.settings)
                } label: {
                    Label("Steam Controller", systemImage: "dot.radiowaves.left.and.right")
                }
            } header: {
                SettingsPageHeader("Game Input")
            } footer: {
                SettingsFooter {
                    Text("Controllers connect automatically. These defaults apply to new sessions. You can also change controller input from stream controls during a game.")
                }
            }

            Section {
                settingsSlider("Vibration Strength", value: $store.settings.controllerRumbleStrength,
                    range: NativeStreamControllerRumbleGain.range, step: 0.64, format: NativeStreamControllerRumbleGain.label)
                Toggle("Phone Vibration", isOn: $store.settings.phoneRumbleFallback)
            } header: {
                SettingsPageHeader("Vibration")
            } footer: {
                SettingsFooter {
                    Text("Set strength to 0% to turn vibration off. Phone vibration is used when the controller has no vibration support.")
                }
            }

            if store.settings.controllerTouchPromptDismissed {
                Section {
                    Button("Show Touch Controller Prompt Again") {
                        store.settings.controllerTouchPromptDismissed = false
                    }
                } footer: {
                    SettingsFooter {
                        Text("Ask about on-screen controls in a new session when a physical controller is connected and touch controls are enabled.")
                    }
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
                Label("Replay Stream Tutorial", systemImage: "questionmark.circle")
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

    /// One slider row shape, so a label, its value and its accessibility value never drift apart:
    /// the settings row with `OpenNOWSlider`, which shows the value itself. The row puts it beside
    /// the label where there is room and under it otherwise.
    // MARK: DLSS

    /// Sent only when a session is created, so a running session keeps what it started with.
    @ViewBuilder
    private var dlssOverridesSection: some View {
        let entitlements = store.subscription?.dlssOverrideEntitlements
        if let entitlements, entitlements.hasAnyOverride {
            if entitlements.superResolution {
                Section {
                    dlssModelPicker(DLSSOverrides.superResolutionModels, selection: dlssBinding(\.srModel))
                    OpenNOWSettingsPicker("Upscaling Mode", selection: dlssSuperResolutionMode,
                                          options: DLSSOverrides.SuperResolutionMode.allCases.map {
                                              OpenNOWOption(value: $0, label: $0.label)
                                          },
                                          presentation: .menu)
                    if store.settings.dlssOverrides.superResolutionMode == .custom {
                        settingsSlider(
                            "Input Resolution",
                            value: Binding(get: { Double(store.settings.dlssOverrides.srScale) },
                                           set: { dlssBinding(\.srScale).wrappedValue = Int($0.rounded()) }),
                            range: Double(DLSSOverrides.customScaleRange.lowerBound)...Double(DLSSOverrides.customScaleRange.upperBound),
                            step: 1,
                            format: { "\(Int($0.rounded()))%" }
                        )
                    }
                } header: {
                    SettingsPageHeader("Super Resolution")
                }
            }
            if entitlements.frameGeneration {
                let multipliers = entitlements.dynamicMultipliers
                Section {
                    dlssModelPicker(DLSSOverrides.frameGenerationModels, selection: dlssBinding(\.fgModel))
                    if let first = multipliers.first {
                        Toggle("Dynamic Frame Generation", isOn: dlssDynamicFrameGeneration(defaultMultiplier: first))
                        if store.settings.dlssOverrides.usesDynamicFrameGeneration {
                            OpenNOWSettingsPicker(
                                "Max Frame Multiplier",
                                selection: Binding(get: {
                                    let saved = store.settings.dlssOverrides.fgMultiplier
                                    return multipliers.contains(saved) ? saved : first
                                }, set: { store.settings.dlssOverrides.fgMultiplier = $0 }),
                                options: multipliers.map { OpenNOWOption(value: $0, label: "\($0)×") },
                                presentation: .segmented)
                        }
                    }
                } header: {
                    SettingsPageHeader("Frame Generation")
                } footer: {
                    if multipliers.isEmpty {
                        SettingsFooter { Text("Dynamic Frame Generation requires an eligible RTX 5080 cloud rig.") }
                    }
                }
            }
            if entitlements.rayReconstruction {
                Section {
                    dlssModelPicker(DLSSOverrides.rayReconstructionModels, selection: dlssBinding(\.rrModel))
                } header: {
                    SettingsPageHeader("Ray Reconstruction")
                }
            }
            Section {
                Button("Reset to In-Game") { store.settings.dlssOverrides = .init() }
                    .disabled(store.settings.dlssOverrides == .init())
            } footer: {
                SettingsFooter { Text("Start a new session and enable the matching DLSS feature in the game.") }
            }
        } else {
            Section {
                if store.user == nil {
                    Text("Sign in to check DLSS availability.")
                } else if entitlements == nil {
                    Text("Waiting for membership details.")
                } else {
                    Text("DLSS overrides are unavailable on your current GeForce NOW membership.")
                }
            } header: {
                SettingsPageHeader("DLSS Overrides")
            }
        }
    }

    private func dlssModelPicker(_ models: [Int], selection: Binding<Int>) -> some View {
        OpenNOWSettingsPicker("Model Preset", selection: selection,
                              options: models.map { OpenNOWOption(value: $0, label: DLSSOverrides.modelLabel($0)) },
                              presentation: .menu)
    }

    private func dlssBinding(_ keyPath: WritableKeyPath<DLSSOverrides, Int>) -> Binding<Int> {
        Binding(get: { store.settings.dlssOverrides[keyPath: keyPath] }, set: { value in
            var updated = store.settings.dlssOverrides
            updated[keyPath: keyPath] = value
            updated.normalize()
            store.settings.dlssOverrides = updated
        })
    }

    private var dlssSuperResolutionMode: Binding<DLSSOverrides.SuperResolutionMode> {
        Binding(get: { store.settings.dlssOverrides.superResolutionMode }, set: { mode in
            var updated = store.settings.dlssOverrides
            updated.srMode = mode.rawValue
            if mode != .inGame && updated.srModel == 0 { updated.srModel = 1 }
            updated.srScale = mode.fixedScale ?? DLSSOverrides.defaultCustomScale
            store.settings.dlssOverrides = updated
        })
    }

    private func dlssDynamicFrameGeneration(defaultMultiplier: Int) -> Binding<Bool> {
        Binding(get: { store.settings.dlssOverrides.usesDynamicFrameGeneration }, set: { enabled in
            var updated = store.settings.dlssOverrides
            updated.fgMode = enabled ? 1 : 0
            if enabled {
                if updated.fgModel == 0 { updated.fgModel = 1 }
                updated.fgMultiplier = defaultMultiplier
            }
            updated.normalize()
            store.settings.dlssOverrides = updated
        })
    }

    private func settingsSlider(
        _ title: String,
        value: Binding<Double>,
        range: ClosedRange<Double>,
        step: Double,
        format: @escaping (Double) -> String
    ) -> some View {
        LabeledContent {
            OpenNOWSlider(value: value, in: range, step: step, accessibilityLabel: title, format: format)
                .frame(minWidth: Self.sliderMinimumWidth)
        } label: {
            OpenNOWSettingLabel(title)
        }
        .settingsWideControlRow()
    }

    // MARK: Interface

    /// Interface › Appearance (§6.5), in desktop's order: the theme pack tiles, Auto · Light · Dark,
    /// the accent swatches and Translucent interface, then the background with its custom photo rows.
    private var interfaceAppearanceSection: some View {
        let hasCustomBackground = store.settings.catalogWallpaperFilename != nil
        let pack = ThemePack.pack(id: store.settings.themePack)
        return Section {
            VStack(alignment: .leading, spacing: 10) {
                OpenNOWSettingLabel("Theme", description: "Applies the pack's appearance, accent and surfaces")
                OpenNOWThemePackPicker(selection: $store.settings.themePackChoice)
            }
            .padding(.vertical, 6)

            LabeledContent {
                OpenNOWSegmented(selection: $store.settings.appTheme,
                                 options: AppThemeMode.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                 accessibilityLabel: "Appearance")
            } label: {
                OpenNOWSettingLabel("Appearance")
            }

            VStack(alignment: .leading, spacing: 10) {
                OpenNOWSettingLabel("Accent")
                OpenNOWWrapLayout {
                    ForEach(ThemeAccentChoice.allCases) { choice in
                        SettingsAccentSwatch(choice: choice, color: choice.color(pack: pack),
                                             isSelected: store.settings.accentChoice == choice) {
                            store.settings.accentChoice = choice
                        }
                    }
                }
                .accessibilityElement(children: .contain)
                .accessibilityLabel("Accent")
            }
            .padding(.vertical, 6)

            Toggle(isOn: $store.settings.translucentUI) {
                OpenNOWSettingLabel("Translucent interface",
                                    description: "Use translucent shell surfaces when supported")
            }

            LabeledContent {
                OpenNOWSegmented(selection: $store.settings.background,
                                 options: AppBackgroundStyle.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                 accessibilityLabel: "Background")
            } label: {
                OpenNOWSettingLabel("Background")
            }

        #if os(iOS)
            if store.settings.background == .custom {
                PhotosPicker(selection: $selectedCatalogWallpaperItem, matching: .images) {
                    Label(
                        hasCustomBackground ? "Replace Image" : "Choose Image",
                        systemImage: "photo.on.rectangle"
                    )
                }
                .disabled(catalogWallpaperImportInProgress)
                .onChangeCompat(of: selectedCatalogWallpaperItem) { item in
                    guard let item else { return }
                    Task { await importCatalogWallpaper(item) }
                }

                if catalogWallpaperImportInProgress {
                    HStack(spacing: 10) {
                        ProgressView()
                        Text("Preparing image…").foregroundStyle(theme.textMuted)
                    }
                }

                if hasCustomBackground {
                    settingsSlider(
                        "Image opacity",
                        value: $store.settings.backgroundImageOpacity,
                        range: 0...1,
                        step: 0.05,
                        format: { String(format: "%.0f%%", $0 * 100) }
                    )
                    Button("Remove Image") {
                        resetCatalogWallpaperImage()
                    }
                }

                if let catalogWallpaperImportError {
                    Text(catalogWallpaperImportError)
                        .font(.openNow.caption)
                        .foregroundStyle(theme.dangerText)
                }
            }
            #endif
        } header: {
            SettingsPageHeader("Appearance")
        } footer: {
            SettingsFooter {
                Text("Auto follows the system's light or dark setting. Theme uses the accent that comes with the theme.")
            }
        }
    }

    private var interfaceCatalogSection: some View {
        Section {
            OpenNOWSettingsPicker("Open App To", selection: $store.settings.launchPage,
                                  options: AppLaunchPage.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                  presentation: .segmented)
            Toggle("Compact Cards", isOn: $store.settings.compactGameCards)
            Toggle("Card Titles", isOn: $store.settings.showCardTitles)
            Toggle("Store Labels", isOn: $store.settings.showGameStoreLabels)
            Toggle("Pinned badge", isOn: $store.settings.showFavoriteIconOnGameCards)
            settingsSlider(
                "Card Size",
                value: $store.settings.posterSizeScale,
                range: 0.75...1.4,
                step: 0.05,
                format: { String(format: "%.0f%%", $0 * 100) }
            )
        } header: {
            SettingsPageHeader("Catalog")
        } footer: {
            SettingsFooter {
                Text("Turning card titles off leaves posters as pure box art. The pinned badge puts a star on games pinned to Home.")
            }
        }
    }

    /// Interface › Console mode (§5.1): desktop's Startup and Automatic switching rows, with its
    /// copy (`DesktopSettingsConsolePage.qml`), for touch instead of a mouse.
    @ViewBuilder
    private var interfaceConsoleModeSections: some View {
        Section {
            Toggle(isOn: $store.settings.launchInConsoleMode) {
                OpenNOWSettingLabel("Start in console mode",
                                    description: "Remember this choice for the next time OpenNOW launches")
            }
        } header: {
            SettingsPageHeader("Startup")
        } footer: {
            #if canImport(UIKit)
            if UIDevice.current.userInterfaceIdiom == .phone {
                SettingsFooter {
                    Text("On iPhone, console mode shows in landscape. Portrait keeps touch mode.")
                }
            }
            #endif
        }
        Section {
            Toggle(isOn: $store.settings.switchToConsoleOnPad) {
                OpenNOWSettingLabel("Enter console mode when a controller is the only input",
                                    description: "Ignored while you have touched the screen in the last 30 seconds")
            }
            Toggle(isOn: $store.settings.leaveConsoleOnTouch) {
                OpenNOWSettingLabel("Leave console mode on touch",
                                    description: "Keeps your place in the grid when the shell swaps")
            }
        } header: {
            SettingsPageHeader("Automatic Switching")
        }
    }

    private var interfaceStatsSection: some View {
        Section {
            Toggle("Show Stats While Streaming", isOn: $store.settings.showStatsOverlay)

            if store.settings.showStatsOverlay {
                OpenNOWSettingsPicker("Style", selection: $store.settings.streamerPreferences.statsStyle,
                                      options: StreamStatsStyle.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .segmented)
                OpenNOWSettingsPicker("Position", selection: $store.settings.streamerPreferences.statsPosition,
                                      options: StreamStatsPosition.allCases.map { OpenNOWOption(value: $0, label: $0.label) },
                                      presentation: .segmented)
                SettingsSubpageLink(title: "Stats Metrics") {
                    StatsMetricsPicker(metrics: $store.settings.streamStatsMetrics,
                                       showClock: $store.settings.streamerPreferences.showStatsClock)
                } label: {
                    LabeledContent("Metrics", value: "\(store.settings.streamStatsMetrics.enabledCount + (store.settings.streamerPreferences.showStatsClock ? 1 : 0)) shown")
                }
            }
        } header: {
            SettingsPageHeader("Stats HUD")
        } footer: {
            SettingsFooter {
                Text("Choose which numbers appear over the game. Immersive mode in Stream Controls can hide the HUD even when statistics are enabled.")
            }
        }
    }

    private var interfaceStreamControlsSection: some View {
        Section {
            Toggle("Immersive Mode", isOn: $store.settings.hideStreamButtons)
            Toggle("Keep Session Awake", isOn: $store.settings.showAntiAfkIndicator)
        } header: {
            SettingsPageHeader("Stream Controls")
        } footer: {
            SettingsFooter {
                Text("Immersive mode hides stream controls, stats, and the system status bar. Double tap near the top to show or hide them. Keeping the session awake nudges the cursor by a pixel after two idle minutes; a dot in the corner shows while it is doing that.")
            }
        }
    }

    private var interfaceSoundSessionSection: some View {
        Section {
            Toggle("Session Counter", isOn: $store.settings.sessionCounterEnabled)
            Toggle("Session Report", isOn: $store.settings.showSessionReportAfterStream)
            if ReportDestination.configuration != nil {
                Toggle("Send Session Reports", isOn: $store.settings.sendSessionReports)
            }
            Toggle("Chime When Ready", isOn: $store.settings.queueReadySound)
            #if !os(tvOS)
            Toggle("Queue Live Activities", isOn: $store.settings.queueLiveActivitiesEnabled)
            #endif
        } header: {
            SettingsPageHeader("Sessions")
        } footer: {
            SettingsFooter {
                Text("The session report appears after a stream ends and scores how the connection held up. Sending session reports gives the developers of this build each session's measurements, the game's name and your device model, and nothing else. The chime plays once when a rig frees up, so you can put the phone down while you wait for a long queue.")
            }
        }
    }

    private var privacySection: some View {
        Section {
            Label("No Usage Analytics", systemImage: "checkmark.shield")
            SettingsSubpageLink(title: "Privacy Policy") {
                OpenNOWPrivacyPolicyView()
            } label: {
                Label("Privacy Policy", systemImage: "hand.raised")
            }
        } header: {
            SettingsPageHeader("Privacy")
        } footer: {
            SettingsFooter {
                Text("OpenNOW does not run usage analytics. Diagnostics leave this device only when you choose to export, upload logs, submit a problem report, or turn on Send Session Reports.")
            }
        }
    }

    private var experimentalSection: some View {
        Section {
            Toggle("L4S Low Latency", isOn: $store.settings.enableL4S)
        } header: {
            SettingsPageHeader("Experimental")
        } footer: {
            SettingsFooter {
                Text("L4S is negotiated with the server and may be refused. If a game stops launching after you turn it on, turn it off again first.")
            }
        }
    }

    private var reportProblemSection: some View {
        Section {
            Button {
                bugReportDeck = store.bugReportPreflightDeck()
            } label: {
                Label("Report a Problem", systemImage: "ladybug")
            }
        } footer: {
            SettingsFooter {
                Text("Sends what OpenNOW already knows about this device and your last session, so you don't have to remember your settings.")
            }
        }
    }

    private var advancedSection: some View {
        Section {
            SettingsSubpageLink(title: "Decoders") {
                CodecDiagnosticsView()
            } label: {
                Label("Decoders", systemImage: "cpu")
            }
            SettingsSubpageLink(title: "Network Log") {
                DebugLogView()
            } label: {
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
                        diagnosticsExportStatus = "Copied a compact build and tier summary with the full log paste link at the end."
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
                    Text("Sanitizing app, API, queue, and stream logs…")
                        .foregroundStyle(theme.textMuted)
                }
            }
            if let diagnosticsExportStatus {
                Text(diagnosticsExportStatus)
                    .font(.openNow.caption)
                    .foregroundStyle(theme.successText)
            }
            if let diagnosticsExportError {
                Text(diagnosticsExportError)
                    .font(.openNow.caption)
                    .foregroundStyle(theme.dangerText)
            }
            #else
            ShareLink(item: store.diagnosticsReport) {
                Label("Share Redacted Diagnostics", systemImage: "square.and.arrow.up")
            }
            #endif
        } header: {
            SettingsPageHeader("Codec Diagnostics")
        } footer: {
            SettingsFooter {
                Text("Includes detailed redacted API requests and responses, launch, queue, stream, codec, device, settings, telemetry, and recent OpenNOW logs. Uploads use an unlisted public paste that expires after 7 days. Credentials, tokens, cookies, OAuth values, email addresses, local user paths, identifiers, IP addresses, and long opaque values are removed or fingerprinted before upload. Only the compact summary and paste link are copied.")
            }
        }
    }

    private var dataSection: some View {
        Section {
            Button {
                setupCompletedVersion = 0
            } label: {
                Label("Replay Welcome Tour", systemImage: "sparkles")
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
                    store.clearDefaultGameVariants()
                } label: {
                    Label("Clear Default Launchers", systemImage: "star.slash")
                }
            }

            if !store.settings.favoriteGameIds.isEmpty {
                Button(role: .destructive) {
                    store.clearFavorites()
                } label: {
                    Label("Clear Favorites", systemImage: "heart.slash")
                }
            }

            Button(role: .destructive) {
                ask(.resetSettings)
            } label: {
                Label("Reset Settings", systemImage: "arrow.counterclockwise")
            }

            Button(role: .destructive) {
                ask(.resetApp)
            } label: {
                Label("Reset App", systemImage: "arrow.triangle.2.circlepath")
            }
        } header: {
            SettingsPageHeader("Data")
        }
    }

    private var aboutSection: some View {
        Section {
            Button {
                bugReportDeck = store.bugReportPreflightDeck()
            } label: {
                Label("Report a Problem", systemImage: "ladybug")
            }

            LabeledContent("OpenNOW iOS", value: "Version \(appVersion)")
            LabeledContent("Build", value: buildNumber)
            LabeledContent("Platform", value: OpenNOWPlatform.displayName)
            Link(destination: URL(string: "https://github.com/volturine/OpenNOW")!) {
                Label("OpenNOW Repository", systemImage: "chevron.left.forwardslash.chevron.right")
            }
            Link(destination: URL(string: "https://github.com/Kief5555")!) {
                Label("Kiefer", systemImage: "person.crop.circle")
            }
            Link(destination: URL(string: "https://github.com/zortos293")!) {
                Label("Zortos", systemImage: "person.crop.circle")
            }
        } header: {
            SettingsPageHeader("About")
        }
    }

    private var thanksSection: some View {
        Section {
            Text("Thanks to the people helping improve OpenNOW for everyone.")
                .foregroundStyle(theme.textMuted)
            LabeledContent("DarkevilPT", value: "Community support")
        } header: {
            SettingsPageHeader("Thanks")
        }
    }

    private func savedAccountRow(_ account: SavedAccount) -> some View {
        let selected = account.userId == store.user?.userId

        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 12) {
                OpenNOWAvatar(initial: accountInitial(account), size: 38)

                VStack(alignment: .leading, spacing: 2) {
                    Text(account.displayName.isEmpty ? "NVIDIA Account" : account.displayName)
                        .font(.openNow.rowTitle)
                        .lineLimit(1)
                    Text(accountSubtitle(account))
                        .font(.openNow.caption)
                        .foregroundStyle(theme.textMuted)
                        .lineLimit(1)
                }

                Spacer(minLength: 8)

                if store.switchingAccountUserId == account.userId {
                    ProgressView()
                        .accessibilityLabel("Switching account")
                } else if selected {
                    Text("Active")
                        .font(.openNow.small)
                        .foregroundStyle(theme.successText)
                } else {
                    Button("Switch") {
                        Task { await store.switchAccount(to: account.userId) }
                    }
                    .settingsInlineButton()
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

    /// The account card's detail line: the email, or what the card leads to. The tier has
    /// its own badge on the card.
    private var accountLandingDetail: String {
        if let email = landingAccount?.email?.nonEmpty ?? store.user?.email?.nonEmpty {
            return email
        }
        return store.user == nil && landingAccount == nil ? "Sign in to sync your GeForce NOW account" : "Manage account"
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

    private func formatStorageGb(_ value: Double) -> String {
        value == floor(value) ? "\(Int(value)) GB" : String(format: "%.1f GB", value)
    }

    private func formatStoragePercent(_ value: Double) -> String {
        "\(Int((value * 100).rounded()))% used"
    }

    private func percentLabel(_ value: Double) -> String {
        "\(Int((value * 100).rounded()))%"
    }

    private func storageUsageTint(_ value: Double) -> Color {
        if value >= 0.9 { return theme.coral }
        if value >= 0.75 { return theme.ledAmber }
        return theme.focus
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
        let tierAllowsHDR = StreamSettingsResolver.isHDRAvailable(
            subscription: store.subscription,
            fallbackMembershipTier: store.user?.membershipTier
        )
        #if canImport(UIKit)
        let displayAllowsHDR = UIScreen.main.potentialEDRHeadroom > 1
        #else
        let displayAllowsHDR = false
        #endif
        let codecAllowsHDR = NativeStreamCodecProbe.report().capability(for: .h265)?.launchSafe == true
        return tierAllowsHDR && displayAllowsHDR && codecAllowsHDR
    }

    private var currentMembershipTier: String? {
        store.subscription?.membershipTier ?? store.user?.membershipTier
    }

    private var fpsValues: [Int] {
        SettingsStreamQualityOptions.frameRates(membershipTier: currentMembershipTier)
    }

    private var streamPresetBinding: Binding<StreamPreset> {
        Binding(
            get: { store.settings.streamPreset },
            set: { preset in
                store.settings = StreamSettingsResolver.settings(
                    store.settings,
                    applying: preset,
                    membershipTier: currentMembershipTier
                )
                store.settings.metalFXQualityPreset = .manual
                enforceAvailableResolution()
                enforceAvailableFPS()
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
            store.settings.preferredResolution = value
            store.settings.streamPreset = .custom
            store.settings.metalFXQualityPreset = .manual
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

    private func metalFXPresetLabel(_ preset: MetalFXQualityPreset) -> String {
        guard preset != .manual, let choice = metalFXChoice(preset) else { return preset.label }
        return "\(preset.label) · \(choice.label)"
    }

    private func applyMetalFXQualityPreset() {
        guard store.settings.metalFXUpscalingEnabled,
              store.settings.metalFXQualityPreset != .manual else { return }
        guard let choice = metalFXChoice(store.settings.metalFXQualityPreset) else {
            store.settings.metalFXQualityPreset = .manual
            return
        }
        store.settings.preferredResolution = choice.value
        store.settings.streamPreset = .custom
    }

    private var metalFXResolutionSummary: String {
        let profile = StreamSettingsResolver.profile(for: store.settings, membershipTier: currentMembershipTier)
        let source = CGSize(width: profile.width, height: profile.height)
        let target = NativeStreamVideoEffectsPolicy.presentationSize(source: source,
            display: metalFXDisplaySize, stretch: store.settings.streamerPreferences.stretchStreamToFill)
        let eligible = NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: target) != nil
        let status = eligible ? "Eligible for MetalFX" : "No upscale at this resolution"
        return "\(status): \(profile.width) × \(profile.height) → \(Int(target.width.rounded())) × \(Int(target.height.rounded())). Landscape estimate; the stream status shows the actual output area. MetalFX requires a supported physical device."
    }

    private func customStreamBinding<Value: Equatable>(
        _ keyPath: WritableKeyPath<AppSettings, Value>
    ) -> Binding<Value> {
        Binding(
            get: { store.settings[keyPath: keyPath] },
            set: { value in
                // Choosing the value already chosen is not a custom setting.
                guard store.settings[keyPath: keyPath] != value else { return }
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
        catalogWallpaperImportInProgress = true
        catalogWallpaperImportError = nil
        defer {
            catalogWallpaperImportInProgress = false
            selectedCatalogWallpaperItem = nil
        }

        do {
            guard let data = try await item.loadTransferable(type: Data.self) else {
                throw CatalogWallpaperStorageError.invalidImage
            }
            let filename = try await Task.detached(priority: .userInitiated) {
                try CatalogWallpaperStorage.storeSelectedImageData(data)
            }.value
            store.settings.catalogWallpaperFilename = filename
            store.settings.background = .custom
            store.persistSettings()
            CatalogWallpaperStorage.pruneManagedWallpapers(keeping: filename)
        } catch is CancellationError {
            return
        } catch {
            catalogWallpaperImportError = error.localizedDescription
        }
    }

    private func resetCatalogWallpaperImage() {
        store.settings.catalogWallpaperFilename = nil
        store.settings.background = .gradient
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
        if value == floor(value) {
            return "\(Int(value)) hr"
        }
        return String(format: "%.1f hr", value)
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

    private func resolutionAvailable(_ choice: StreamSettingsResolver.StreamResolutionChoice) -> Bool {
        StreamSettingsResolver.isResolutionAvailable(choice, membershipTier: currentMembershipTier)
    }

    private func resolutionLabel(
        for choice: StreamSettingsResolver.StreamResolutionChoice,
        available: Bool
    ) -> String {
        var label = SettingsStreamQualityOptions.resolutionLabel(choice, available: available)
        if store.settings.metalFXUpscalingEnabled {
            let source = StreamSettingsResolver.pixelSize(choice.value)
            let target = NativeStreamVideoEffectsPolicy.presentationSize(source: source,
                display: metalFXDisplaySize, stretch: store.settings.streamerPreferences.stretchStreamToFill)
            label += NativeStreamVideoEffectsPolicy.upscaleSize(source: source, destination: target) != nil
                ? " · MetalFX eligible" : " · No upscale"
        }
        return label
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

    private func enforceAvailableFPS() {
        if !fpsValues.contains(store.settings.preferredFPS) {
            store.settings.preferredFPS = fpsValues.last ?? 60
            store.settings.streamPreset = .custom
        }
    }

    private func enforceAvailableHDR() {
        if store.settings.hdrEnabled && !hdrAvailable {
            store.settings.hdrEnabled = false
        }
    }

    private func enforceAvailableCodec() {
        if !codecValues.contains(store.settings.preferredCodec) {
            store.settings.preferredCodec = "H264"
            store.settings.streamPreset = .custom
        }
    }

    private var codecSelectionBinding: Binding<String> {
        Binding(
            get: {
                codecValues.contains(store.settings.preferredCodec)
                    ? store.settings.preferredCodec
                    : "H264"
            },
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

private struct StatsMetricsPicker: View {
    @Binding var metrics: StreamStatsMetrics
    @Binding var showClock: Bool

    var body: some View {
        SettingsForm {
            Section {
                metricToggle("Frame Rate", \.fps)
                metricToggle("Displayed FPS", \.displayedFPS)
                metricToggle("Ping", \.ping)
                metricToggle("Decode Time", \.latency)
                metricToggle("Bitrate", \.bitrate)
                metricToggle("Packet Loss", \.packetLoss)
            } header: {
                SettingsPageHeader("Connection")
            }

            Section {
                metricToggle("Resolution", \.resolution)
                metricToggle("Renderer status", \.renderer)
                metricToggle("GPU", \.gpu)
                metricToggle("Codec", \.codec)
                metricToggle("Server", \.location)
                metricToggle("Battery", \.battery)
                metricToggle("Session battery", \.sessionBattery)
                metricToggle("Network Type", \.connection)
                Toggle("Clock", isOn: $showClock)
            } header: {
                SettingsPageHeader("Session")
            } footer: {
                SettingsFooter {
                    Text("At least one metric stays on. To hide the HUD entirely, turn off Show Stats While Streaming.")
                }
            }
        }
        .navigationTitle("Stats Metrics")
        .navigationBarTitleDisplayMode(.inline)
    }

    private func metricToggle(_ title: String, _ keyPath: WritableKeyPath<StreamStatsMetrics, Bool>) -> some View {
        let isLastEnabled = metrics[keyPath: keyPath] && metrics.enabledCount == 1
        return Toggle(title, isOn: Binding(
            get: { metrics[keyPath: keyPath] },
            set: { newValue in
                // Never let the HUD empty out — there is no way to recover from inside a stream.
                guard newValue || metrics.enabledCount > 1 else { return }
                metrics[keyPath: keyPath] = newValue
            }
        ))
        .disabled(isLastEnabled)
    }
}

private struct OpenNOWPrivacyPolicyView: View {
    var body: some View {
        SettingsForm {
            Section {
                Text("OpenNOW is a client for a GeForce NOW account you provide. OpenNOW does not sell personal information, serve its own advertising, or run usage analytics.")
            } header: {
                SettingsPageHeader("Overview")
            }

            Section {
                Text("Account authorization tokens are stored in Apple Keychain. App preferences, a selected catalog wallpaper, a random device identifier, catalog cache, favorites, launcher choices, and resumable-session state are stored locally so the app can work reliably across launches.")
            } header: {
                SettingsPageHeader("Information on This Device")
            }

            Section {
                Text("When you sign in, browse games, link stores, or start a stream, the app communicates directly with NVIDIA and the selected GeForce NOW alliance provider. Those services receive the account, device, network, and session information needed to provide their service under their own privacy terms.")
                Text("Free-tier server selection can contact PrintedWaste queue endpoints. OpenNOW does not send OAuth passwords to PrintedWaste.")
                Text("If you explicitly choose Upload Redacted Logs, OpenNOW sends a strictly sanitized diagnostic artifact to paste.rtech.support. The unlisted paste expires after seven days. The app does not upload diagnostics automatically.")
                Text("If you submit a problem report, your description, sanitized diagnostics and the last session's measurements are sent to the developers of this build through GitHub. If you turn on Send Session Reports, each session's measurements, the game's name and your device model are sent the same way.")
            } header: {
                SettingsPageHeader("Services You Contact")
            }

            Section {
                Text("If enabled, queue status can be shown using local notifications and Live Activities. These features are processed by the app and Apple system services on your device.")
            } header: {
                SettingsPageHeader("Apple Features")
            }

            Section {
                Text("You can sign out one or all accounts, clear cached images and catalog data, reset settings, or reset the entire app from Settings. Resetting removes locally stored OpenNOW data and Keychain credentials.")
            } header: {
                SettingsPageHeader("Your Choices")
            }

            Section {
                Link("Open an OpenNOW privacy issue", destination: URL(string: "https://github.com/volturine/OpenNOW/issues")!)
            } header: {
                SettingsPageHeader("Contact")
            }
        }
        .navigationTitle("Privacy Policy")
        .navigationBarTitleDisplayMode(.inline)
    }
}

private struct SettingsUsesWideLayoutKey: EnvironmentKey {
    static let defaultValue = false
}

private extension EnvironmentValues {
    /// True inside the two-pane layout, whose own stack pushes Session History.
    var settingsUsesWideLayout: Bool {
        get { self[SettingsUsesWideLayoutKey.self] }
        set { self[SettingsUsesWideLayoutKey.self] = newValue }
    }
}

/// Every settings page's form, styled in one place (§6.5) by the shared `OpenNOWForm`.
private struct SettingsForm<Content: View>: View {
    @ViewBuilder let content: Content

    var body: some View {
        OpenNOWForm { content }
    }
}

/// A section's header (§6.5: `SettingsPageHeader` → `OpenNOWSectionHeader`). In console
/// Settings' rows it also spaces the sections apart.
private struct SettingsPageHeader: View {
    let title: String

    @Environment(\.consoleSettings) private var console

    init(_ title: String) { self.title = title }

    var body: some View {
        OpenNOWSectionHeader(title)
            .padding(.top, console == nil ? 0 : 18)
            .padding(.bottom, console == nil ? 0 : 4)
    }
}

/// A section's footer (`OpenNOWFormFooter`).
private struct SettingsFooter<Content: View>: View {
    @ViewBuilder let content: Content

    @Environment(\.consoleSettings) private var console

    var body: some View {
        OpenNOWFormFooter { content }
            .padding(.vertical, console == nil ? 0 : 8)
    }
}

/// Account › Session History (§6.5): a list row that pushes the page on whichever stack is
/// showing, the narrow one after Account or the wide one from the content pane.
private struct SettingsSessionHistoryRow: View {
    let openInStack: () -> Void
    let openInWideLayout: () -> Void
    /// Console Settings shows it as a subpage of the rows pane.
    let openInConsole: () -> Void

    @Environment(\.settingsUsesWideLayout) private var usesWideLayout
    @Environment(\.consoleSettings) private var console

    var body: some View {
        if console != nil {
            Button(action: openInConsole) {
                Label("Session History", systemImage: "clock.arrow.circlepath")
            }
        } else {
            OpenNOWListRow(title: "Session History", summary: "Play time and battery for streams on this device",
                           systemImage: "clock.arrow.circlepath") {
                if usesWideLayout { openInWideLayout() } else { openInStack() }
            }
        }
    }
}

/// The account card (§6.5): the avatar (52 with a 3 pt ring on the landing), the name in Nunito
/// Black, the tier badge and a detail line. `compact` is the wide layout's rail card, which is
/// selected while Account is open.
private struct SettingsAccountCard: View {
    let summary: OpenNOWProfileSummary
    let detail: String
    var compact = false
    var isSelected = false
    let action: () -> Void

    @Environment(\.openNowTheme) private var theme
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        let lineLimit = dynamicTypeSize.isAccessibilitySize ? nil : 2
        return Button(action: action) {
            HStack(spacing: 14) {
                OpenNOWAvatar(initial: summary.initial, size: compact ? 40 : 52, ringWidth: compact ? 2 : 3)
                VStack(alignment: .leading, spacing: 4) {
                    Text(summary.name)
                        .font(OpenNOWFont.nunito(compact ? 16 : 20, .black, relativeTo: compact ? .body : .title3))
                        .foregroundStyle(theme.label)
                        .lineLimit(lineLimit)
                    if let tier = summary.tier {
                        OpenNOWTierBadge(tier: tier)
                    }
                    Text(detail)
                        .font(.openNow.caption)
                        .foregroundStyle(theme.textMuted)
                        .lineLimit(lineLimit)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .multilineTextAlignment(.leading)
                if !compact {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 13, weight: .medium))
                        .foregroundStyle(theme.textMuted)
                        .accessibilityHidden(true)
                }
            }
            .padding(.horizontal, compact ? OpenNOWSpacing.rowInsetH(horizontalSizeClass) - 4 : 16)
            .padding(.vertical, compact ? 10 : 14)
            .frame(maxWidth: .infinity, minHeight: compact ? 64 : 80, alignment: .leading)
        }
        .buttonStyle(AccountCardStyle(compact: compact, isSelected: isSelected))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel([summary.name, summary.tier, detail].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint("Opens account settings")
        .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : .isButton)
    }

    private struct AccountCardStyle: ButtonStyle {
        let compact: Bool
        let isSelected: Bool

        func makeBody(configuration: Configuration) -> some View {
            AccountCardBody(configuration: configuration, compact: compact, isSelected: isSelected)
        }
    }

    private struct AccountCardBody: View {
        let configuration: ButtonStyleConfiguration
        let compact: Bool
        let isSelected: Bool

        @Environment(\.openNowTheme) private var theme

        var body: some View {
            let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous)
            Group {
                if compact {
                    // A rail row: clear at rest, like the category rows under it.
                    configuration.label
                        .background(isSelected ? theme.raisedStrong
                                    : configuration.isPressed ? theme.raised : Color.clear, in: shape)
                } else {
                    configuration.label
                        .background(configuration.isPressed ? theme.raised : Color.clear, in: shape)
                        .settingsPanel()
                }
            }
            .contentShape(shape)
            .openNowInteractive(shape, isPressed: configuration.isPressed, showsHover: !isSelected)
        }
    }
}

/// An accent choice (§6.5): a swatch of the accent as the current appearance draws it, and its
/// name, on a chip. Drawn from the live theme, so it changes with the appearance at once.
private struct SettingsAccentSwatch: View {
    let choice: ThemeAccentChoice
    let color: Color
    let isSelected: Bool
    let action: () -> Void

    @Environment(\.openNowTheme) private var theme

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Circle()
                    .fill(color)
                    .frame(width: 18, height: 18)
                    .overlay(Circle().strokeBorder(theme.seam, lineWidth: 1))
                    .overlay {
                        if isSelected {
                            // Every accent takes the same ink in an appearance (`contrastText`).
                            Image(systemName: "checkmark")
                                .font(.system(size: 9, weight: .heavy))
                                .foregroundStyle(theme.focusText)
                        }
                    }
                    .accessibilityHidden(true)
                Text(choice.label)
            }
        }
        .buttonStyle(OpenNOWChipStyle(isSelected: isSelected))
        .consoleSettingsItem(radius: OpenNOWRadius.chip, onActivate: action)
        .accessibilityLabel(choice.label)
        .accessibilityAddTraits(isSelected ? .isSelected : [])
    }
}

private extension View {
    /// A settings panel outside a form: `panel` with a 1 pt `seam`, radius `card`.
    func settingsPanel() -> some View {
        modifier(SettingsPanelBackground())
    }
}

private struct SettingsPanelBackground: ViewModifier {
    @Environment(\.openNowTheme) private var theme

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.card, style: .continuous)
        content
            .background(theme.panel, in: shape)
            .overlay(shape.strokeBorder(theme.seam, lineWidth: 1))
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

private extension String {
    var nonEmpty: String? {
        let trimmed = trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }
}
