import SwiftUI

#if canImport(UIKit)
import UIKit
#endif

private struct CatalogCoveredByStreamKey: EnvironmentKey {
    static let defaultValue = false
}

extension EnvironmentValues {
    var openNowCatalogCoveredByStream: Bool {
        get { self[CatalogCoveredByStreamKey.self] }
        set { self[CatalogCoveredByStreamKey.self] = newValue }
    }
}

struct ContentView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @AppStorage("OpenNOW.iOS.setupCompletedVersion") private var setupCompletedVersion = 0
    #if DEBUG
    @StateObject private var previewControllerShortcuts = CatalogControllerShortcutCoordinator()
    #endif

    var body: some View {
        Group {
            #if DEBUG
            if let queuePosition = debugQueuePreviewPosition {
                StreamLoadingView(coversBottomBar: true)
                    .task {
                        store.installDebugQueuePreview(position: queuePosition,
                            isSettingUp: ProcessInfo.processInfo.arguments.contains("--opennow-setup-preview"))
                    }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-intro-preview") {
                IntroSetupView(onFinish: {})
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-touch-layout-preview") {
                NativeStreamTouchLayoutPreview()
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-store-preview")
                        || ProcessInfo.processInfo.arguments.contains("--opennow-console-preview") {
                HomeView()
                    .environmentObject(previewControllerShortcuts)
                    .task {
                        store.installDebugStorePreview()
                        if ProcessInfo.processInfo.arguments.contains("--opennow-console-preview") {
                            store.settings.consoleHomeEnabled = true
                        }
                    }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-server-picker-preview") {
                PrintedWasteQueueView(game: OpenNOWStore.debugStorePreviewGames[0]) { _ in }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-details-preview") {
                GameLaunchDetailsSheet(game: OpenNOWStore.debugStorePreviewGames[0]) { _ in }
            } else {
                standardContent
            }
            #else
            standardContent
            #endif
        }
        .animation(.easeInOut(duration: 0.35), value: store.isBootstrapping)
        .animation(.easeInOut(duration: 0.35), value: store.user == nil)
        .task {
            #if DEBUG
            guard debugQueuePreviewPosition == nil,
                  !ProcessInfo.processInfo.arguments.contains("--opennow-intro-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-store-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-details-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-server-picker-preview") else { return }
            #endif
            await store.bootstrap()
        }
    }

    @ViewBuilder
    private var standardContent: some View {
        Group {
            if store.isBootstrapping {
                SplashView()
            } else if store.user == nil {
                LoginView()
            } else if setupCompletedVersion < 1 {
                IntroSetupView {
                    setupCompletedVersion = 1
                }
            } else {
                MainTabView(initialPage: store.settings.launchPage)
            }
        }
    }

    #if DEBUG
    private var debugQueuePreviewPosition: Int? {
        ProcessInfo.processInfo.arguments
            .first(where: { $0.hasPrefix("--opennow-queue-preview=") })
            .flatMap { Int($0.split(separator: "=", maxSplits: 1).last ?? "") }
            .map { max(1, $0) }
    }
    #endif
}

private struct IntroSetupView: View {
    @EnvironmentObject private var store: OpenNOWStore
    let onFinish: () -> Void

    var body: some View {
        NavigationStack {
            Form {
                Section("Streaming") {
                    Picker("Stream Profile", selection: profile) {
                        ForEach(StreamPreset.allCases) { preset in
                            Text(preset.label).tag(preset)
                        }
                    }
                }

                Section("Controls") {
                    Toggle("Finger Mouse", isOn: $store.settings.fingerMouseEnabled)
                    if store.settings.fingerMouseEnabled {
                        Toggle("Direct Click", isOn: $store.settings.touch.mouseDirectClick)
                    }
                    Toggle("Show Stream Status", isOn: $store.settings.showStatsOverlay)
                }

                Section("Appearance") {
                    Picker("Accent", selection: $store.settings.uiAccent) {
                        ForEach(UIAccent.allCases) { accent in
                            Text(accent.label).tag(accent)
                        }
                    }
                    Toggle("Catalog Wallpaper", isOn: $store.settings.catalogWallpaperEnabled)
                    if store.settings.catalogWallpaperEnabled {
                        Picker("Wallpaper", selection: $store.settings.catalogWallpaperPreset) {
                            ForEach(CatalogWallpaperPreset.allCases) { preset in
                                Text(preset.label).tag(preset)
                            }
                        }
                    }
                }

                if let subscription = store.subscription, !subscription.isGamePlayAllowed {
                    Section("GeForce NOW") {
                        Label("Gameplay unavailable for this membership", systemImage: "info.circle")
                        Button("Check Membership") {
                            Task { await store.refreshCatalog() }
                        }
                    }
                }
            }
            .navigationTitle("Quick Setup")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") {
                        store.persistSettings()
                        onFinish()
                    }
                }
            }
        }
        .onChangeCompat(of: store.settings) { _ in store.scheduleSettingsSave() }
        .onDisappear { store.flushPendingSettingsSave() }
    }

    private var profile: Binding<StreamPreset> {
        Binding(
            get: { store.settings.streamPreset },
            set: { preset in
                store.settings = StreamSettingsResolver.settings(
                    store.settings,
                    applying: preset,
                    membershipTier: store.subscription?.membershipTier ?? store.user?.membershipTier
                )
            }
        )
    }
}

private struct SplashView: View {
    var body: some View {
        ZStack {
            appBackground
            VStack(spacing: 16) {
                BrandLogoView(size: 88)
                Text("OpenNOW")
                    .font(.largeTitle.bold())
                ProgressView()
                    .padding(.top, 8)
            }
        }
        .ignoresSafeArea()
    }
}

struct MainTabView: View {
    private enum Tab: String, CaseIterable, Hashable {
        case home
        case browse
        case library
        case settings

        var title: String {
            switch self {
            case .home: return "Home"
            case .browse: return "Browse"
            case .library: return "Library"
            case .settings: return "Settings"
            }
        }

        var symbol: String {
            switch self {
            case .home: return "house.fill"
            case .browse: return "square.grid.2x2.fill"
            case .library: return "books.vertical.fill"
            case .settings: return "slider.horizontal.3"
            }
        }
    }

    @EnvironmentObject private var store: OpenNOWStore
    @StateObject private var catalogControllerShortcuts = CatalogControllerShortcutCoordinator()
    @State private var selectedTab: Tab
    @State private var streamerAutoRetryCount = 0
    @State private var presentedStreamerSession: ActiveSession?
    @State private var bugReportDeck: BugReportPreflightDeck?
    @State private var pendingBugReportDeck: BugReportPreflightDeck?
    @State private var sessionReportPresented = false
    @State private var bugReportPresented = false
    @State private var sidebarVisibility: NavigationSplitViewVisibility = .all
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    private static let maxStreamerAutoRetries = 3

    init(initialPage: AppLaunchPage) {
        let initialTab: Tab
        switch initialPage {
        case .store:
            initialTab = .home
        case .library:
            initialTab = .library
        }
        _selectedTab = State(initialValue: initialTab)
    }

    var body: some View {
        ZStack {
            tabSurface
                .environment(\.openNowCatalogCoveredByStream, presentedStreamerSession != nil)
                .accessibilityHidden(presentedStreamerSession != nil)
                .allowsHitTesting(presentedStreamerSession == nil)
                .opacity(presentedStreamerSession == nil ? 1 : 0)

            if let session = presentedStreamerSession {
                streamerSurface(session: session)
                    .transition(.opacity)
            }
        }
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: presentedStreamerSession?.id)
        .alert("End All Cloud Sessions?", isPresented: Binding(
            get: { store.pendingTerminationConfirmation != nil },
            set: { if !$0 { store.cancelTerminationConfirmation() } }
        ), presenting: store.pendingTerminationConfirmation) { target in
            Button("End All Sessions", role: .destructive) { store.confirmTermination(target) }
            Button("Keep Playing", role: .cancel) { store.cancelTerminationConfirmation() }
        } message: { _ in
            Text("This link will close every game running on your GeForce NOW account. Unsaved progress may be lost. This is not just a disconnect.")
        }
        .onAppear {
            synchronizeCatalogControllerShortcuts()
            // MainTabView can be recreated by upstream auth/bootstrap state updates.
            // Reattach streamer overlay if store already has an active stream session.
            if let activeStream = store.streamSession {
                catalogControllerShortcuts.setEnabled(false)
                Self.dismissFocusedInput()
                presentedStreamerSession = activeStream
            }
        }
        .onChangeCompat(of: store.streamSession) { newValue in
            if let newValue {
                catalogControllerShortcuts.setEnabled(false)
                Self.dismissFocusedInput()
                presentedStreamerSession = newValue
            } else if store.activeSession == nil {
                // Session fully ended; allow the cover to close.
                presentedStreamerSession = nil
            }
        }
        .onChangeCompat(of: store.activeSession?.id) { newId in
            streamerAutoRetryCount = 0
            if newId == nil {
                presentedStreamerSession = nil
            }
        }
        .onChangeCompat(of: presentedStreamerSession?.id) { newValue in
            if newValue != nil {
                Self.dismissFocusedInput()
            }
            synchronizeCatalogControllerShortcuts()
        }
        .onChangeCompat(of: selectedTab) { _ in
            synchronizeCatalogControllerShortcuts()
        }
        .onChangeCompat(of: store.sessionManagementPresented) { _ in
            synchronizeCatalogControllerShortcuts()
        }
        .onChangeCompat(of: store.queueOverlayVisible) { isVisible in
            if isVisible {
                Self.dismissFocusedInput()
            }
            synchronizeCatalogControllerShortcuts()
        }
        .onChangeCompat(of: store.pendingSettingsRoute) { route in
            // Switching the tab is this view's job; pushing to the right page inside Settings is
            // SettingsView's. It clears the request once it has consumed it.
            guard route != nil else { return }
            selectedTab = .settings
        }
        .onDisappear {
            catalogControllerShortcuts.setEnabled(false)
        }
    }

    private var tabSurface: some View {
        // A tab bar is the iPhone idiom and a sidebar is the iPad one. Splitting on size class
        // rather than device also covers Slide Over and Stage Manager, where an iPad is compact.
        Group {
            if horizontalSizeClass == .regular {
                sidebarSurface
            } else {
                tabBarSurface
            }
        }
        .environmentObject(catalogControllerShortcuts)
        .accessibilityHidden(store.queueOverlayVisible)
        .allowsHitTesting(!store.queueOverlayVisible)
        .overlay {
            ZStack {
                if store.queueOverlayVisible {
                    StreamLoadingView(coversBottomBar: true)
                        .environmentObject(store)
                        .transition(.opacity)
                }
            }
            .animation(reduceMotion ? nil : .easeOut(duration: 0.18), value: store.queueOverlayVisible)
        }
        .safeAreaInset(edge: .top) {
            if horizontalSizeClass != .regular, store.canJumpBackToSession, !store.queueOverlayVisible {
                JumpBackStatusBanner()
                    .environmentObject(store)
                    .padding(.horizontal)
                    .padding(.top, 6)
                    .padding(.bottom, 4)
                    .transition(reduceMotion ? .opacity : .move(edge: .top).combined(with: .opacity))
            }
        }
        .confirmationDialog(
            "Choose Input",
            isPresented: Binding(
                get: { store.pendingLaunchInputChoice != nil },
                set: { if !$0 { store.cancelLaunchInputChoice() } }
            ),
            titleVisibility: .visible,
            presenting: store.pendingLaunchInputChoice
        ) { choice in
            ForEach(choice.modes, id: \.self) { mode in
                Button(mode.title) { store.chooseLaunchInputMode(mode) }
            }
            Button("Cancel", role: .cancel, action: store.cancelLaunchInputChoice)
        } message: { choice in
            Text("Choose how to play \(choice.gameTitle).")
        }
        // The report is presented over the tab surface rather than the streamer, so it survives
        // the streamer being torn down and never competes with the video layer for the screen.
        // `Text(verbatim:)` because the title is composed from a game name at runtime. Passing a
        // dynamic string as a LocalizedStringKey puts an empty key in the string catalog and
        // gives translators nothing to work with.
        .confirmationDialog(
            Text(verbatim: store.pendingLaunchConflict?.title ?? ""),
            isPresented: Binding(
                get: { store.pendingLaunchConflict != nil },
                set: { if !$0 { store.cancelPendingLaunch() } }
            ),
            titleVisibility: .visible,
            presenting: store.pendingLaunchConflict
        ) { conflict in
            Button("End and Play \(conflict.request.game.title)", role: .destructive) {
                Haptics.medium()
                store.confirmPendingLaunch()
            }
            Button("Keep Playing \(conflict.runningGame.title)", role: .cancel) {
                store.cancelPendingLaunch()
            }
        } message: { conflict in
            Text(conflict.message)
        }
        .sheet(item: Binding(
            get: { store.sessionReport },
            set: { if $0 == nil { store.dismissSessionReport() } }
        ), onDismiss: {
            sessionReportPresented = false
            if let deck = pendingBugReportDeck {
                pendingBugReportDeck = nil
                bugReportDeck = deck
            }
        }) { report in
            SessionReportView(
                report: report,
                onReportProblem: {
                    // Capture the deck before the report sheet closes: it reads the session the
                    // user is about to complain about, which is gone a moment later.
                    pendingBugReportDeck = store.bugReportPreflightDeck()
                    store.dismissSessionReport()
                },
                onDismiss: { disableFutureReports in
                    store.dismissSessionReport(disableFutureReports: disableFutureReports)
                }
            )
            .environmentObject(store)
            .onAppear { sessionReportPresented = true }
            .presentationDetents([.medium, .large])
            .presentationDragIndicator(.visible)
        }
        .sheet(item: $bugReportDeck, onDismiss: { bugReportPresented = false }) { deck in
            BugReportView(deck: deck) { draft in
                await store.submitBugReport(draft, deck: deck)
            }
            .environmentObject(store)
            .onAppear { bugReportPresented = true }
        }
        .sheet(isPresented: $store.sessionManagementPresented) {
            SessionView()
                .environmentObject(store)
                .task {
                    if store.resumableSessions.isEmpty { await store.refreshRemoteSessions() }
                }
        }
    }

    private var tabBarSurface: some View {
        TabView(selection: $selectedTab) {
            ForEach(Tab.allCases, id: \.self) { tab in
                destination(for: tab)
                    .tabItem { Label(tab.title, systemImage: tab.symbol) }
                    .tag(tab)
            }
        }
        .tint(brandAccent)
    }

    private var sidebarSurface: some View {
        NavigationSplitView(columnVisibility: $sidebarVisibility) {
            // iOS sidebars take an optional selection; a nil write (deselect) is ignored so the
            // detail column can never end up showing nothing.
            List(selection: Binding<Tab?>(
                get: { selectedTab },
                set: { newValue in if let newValue { selectedTab = newValue } }
            )) {
                Section {
                    ForEach(Tab.allCases, id: \.self) { tab in
                        Label(tab.title, systemImage: tab.symbol).tag(tab)
                    }
                }

                // On iPhone the running session lives in a floating banner. Here there is a
                // permanent place for it, which is better: it never covers content and it does
                // not have to compete with the top safe area.
                if store.canJumpBackToSession {
                    Section("Session") {
                        JumpBackStatusBanner()
                            .environmentObject(store)
                            .listRowInsets(EdgeInsets(top: 6, leading: 8, bottom: 6, trailing: 8))
                    }
                }
            }
            .listStyle(.sidebar)
            .navigationTitle("OpenNOW")
        } detail: {
            destination(for: selectedTab)
                // Each tab owns a different navigation path. Replacing the detail without a
                // new identity lets the split column compare Settings paths with another tab's.
                .id(selectedTab)
        }
        .navigationSplitViewStyle(.balanced)
        .tint(brandAccent)
    }

    @ViewBuilder
    private func destination(for tab: Tab) -> some View {
        switch tab {
        case .home: HomeView()
        case .browse: BrowseView()
        case .library: LibraryView()
        case .settings: SettingsView()
        }
    }

    private func streamerSurface(session: ActiveSession) -> some View {
        NativeStreamPresentation {
        StreamerView(
            session: session,
            settings: store.currentStreamerSettings,
            sessionHistory: store.sessionHistory,
            membershipTier: store.subscription?.membershipTier ?? store.user?.membershipTier,
            onTouchLayoutChange: { profile, layout in
                store.updateTouchControlLayout(layout, profile: profile)
            },
            onStreamerPreferencesChange: { preferences in
                store.updateStreamerPreferences(preferences)
            },
            onStreamSharpeningChange: { enabled, amount in
                store.updateStreamSharpening(enabled: enabled, amount: amount)
            },
            onFingerMouseEnabledChange: { enabled in
                store.updateFingerMouseEnabled(enabled)
            },
            onPhoneRumbleFallbackChange: { enabled in
                store.updatePhoneRumbleFallback(enabled)
            },
            onStreamTutorialCompleted: {
                store.setStreamTutorialCompleted(true)
            },
            onControllerTouchPromptDismissed: {
                store.setControllerTouchPromptDismissed(true)
            },
            onStatsOverlayChange: { visible in
                store.updateStreamStatsOverlayVisible(visible)
            },
            onTransportStable: {
                streamerAutoRetryCount = 0
            },
            onStreamTermination: { event in
                guard presentedStreamerSession?.id == session.id, store.activeSession?.id == session.id else { return }
                presentedStreamerSession = nil
                streamerAutoRetryCount = 0
                store.handleNativeStreamTermination(id: session.id, event: event)
            },
            onTransportFailure: {
                Task { @MainActor in
                    let ended = await store.reconcileStreamFailure(id: session.id)
                    guard ended, presentedStreamerSession?.id == session.id else { return }
                    presentedStreamerSession = nil
                    streamerAutoRetryCount = 0
                }
            },
            onSelectedVideoProfileRetry: { reason in
                store.recordStreamRecovery(reason: reason)
            },
            onNativeFallbackRequiresFreshEndpoint: { _ in },
            onRuntimeSample: { sample in
                store.recordStreamRuntimeSample(sample)
            },
            onSettingsChange: { updated in
                store.applyStreamerSettings(updated)
            },
            onBuildBugReportDeck: {
                store.bugReportPreflightDeck()
            },
            onSubmitBugReport: { draft, deck in
                await store.submitBugReport(draft, deck: deck)
            },
            onClose: {
                presentedStreamerSession = nil
                streamerAutoRetryCount = 0
                store.dismissStreamer()
            },
            onRetry: streamerAutoRetryCount < Self.maxStreamerAutoRetries ? {
                presentedStreamerSession = nil
                streamerAutoRetryCount += 1
                store.dismissStreamer()
                store.scheduleStreamerReopen()
            } : nil
        )
        .ignoresSafeArea()
        .environmentObject(store)
        .openNowTheme(store.settings)
        }
        .ignoresSafeArea()
        .id(session.id)
        .zIndex(3000)
        .onAppear {
            catalogControllerShortcuts.setEnabled(false)
        }
    }

    private func synchronizeCatalogControllerShortcuts() {
        let catalogTabSelected = selectedTab == .home || selectedTab == .browse || selectedTab == .library
        catalogControllerShortcuts.setEnabled(
            catalogTabSelected && presentedStreamerSession == nil && !store.queueOverlayVisible
                && !store.sessionManagementPresented
        )
    }

    private static func dismissFocusedInput() {
        #if canImport(UIKit)
        UIApplication.shared.sendAction(
            #selector(UIResponder.resignFirstResponder),
            to: nil,
            from: nil,
            for: nil
        )
        #endif
    }

}

struct OpenNOWUnavailableView<Description: View, Actions: View>: View {
    private let title: String
    private let systemImage: String
    private let description: Description
    private let actions: Actions

    init(
        _ title: String,
        systemImage: String,
        @ViewBuilder description: () -> Description,
        @ViewBuilder actions: () -> Actions
    ) {
        self.title = title
        self.systemImage = systemImage
        self.description = description()
        self.actions = actions()
    }

    var body: some View {
        if #available(iOS 17.0, tvOS 17.0, macOS 14.0, *) {
            ContentUnavailableView {
                Label(title, systemImage: systemImage)
            } description: {
                description
            } actions: {
                actions
            }
        } else {
            VStack(spacing: 12) {
                Image(systemName: systemImage)
                    .font(.system(size: 42, weight: .semibold))
                    .foregroundStyle(.secondary)

                Text(title)
                    .font(.headline)
                    .multilineTextAlignment(.center)

                description
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)

                actions
                    .padding(.top, 2)
            }
            .frame(maxWidth: .infinity, alignment: .center)
            .padding(.horizontal, 20)
            .padding(.vertical, 28)
        }
    }
}

extension OpenNOWUnavailableView where Description == EmptyView, Actions == EmptyView {
    init(_ title: String, systemImage: String) {
        self.init(title, systemImage: systemImage) {
            EmptyView()
        } actions: {
            EmptyView()
        }
    }
}

extension OpenNOWUnavailableView where Actions == EmptyView {
    init(
        _ title: String,
        systemImage: String,
        @ViewBuilder description: () -> Description
    ) {
        self.init(title, systemImage: systemImage, description: description) {
            EmptyView()
        }
    }
}

extension View {
    @ViewBuilder
    func onChangeCompat<Value: Equatable>(
        of value: Value,
        perform action: @escaping (Value) -> Void
    ) -> some View {
        if #available(iOS 17.0, tvOS 17.0, macOS 14.0, *) {
            self.onChange(of: value) { _, newValue in
                action(newValue)
            }
        } else {
            self.onChange(of: value, perform: action)
        }
    }

    @ViewBuilder
    func searchableCompat(
        text: Binding<String>,
        isPresented: Binding<Bool>,
        placement: SearchFieldPlacement,
        prompt: String
    ) -> some View {
        if #available(iOS 17.0, tvOS 17.0, macOS 14.0, *) {
            self.searchable(
                text: text,
                isPresented: isPresented,
                placement: placement,
                prompt: Text(prompt)
            )
        } else {
            self.searchable(
                text: text,
                placement: placement,
                prompt: Text(prompt)
            )
        }
    }
}

private struct JumpBackStatusBanner: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var pendingEnd: SessionEndTarget?
    private let shape = RoundedRectangle(cornerRadius: 14, style: .continuous)

    private var statusColor: Color {
        if store.activeSession == nil || store.sessionAvailability != .available { return .secondary }
        switch currentStatus {
        case 3:
            return .green
        case 2:
            return Color(red: 0.84, green: 0.72, blue: 0.12)
        default:
            return .orange
        }
    }

    private var currentStatus: Int {
        store.activeSession?.status ?? store.primaryRemoteJumpBackSession?.status ?? 1
    }

    private var title: String {
        if let active = store.activeSession {
            return active.game.title
        }
        if let candidate = store.primaryRemoteJumpBackSession,
           let game = store.gameForRemoteSession(candidate) {
            return game.title
        }
        return "Cloud session"
    }

    private var subtitle: String {
        if let session = store.activeSession {
            if store.sessionAvailability == .checking { return "Checking cloud session…" }
            if store.sessionAvailability == .unverified { return "Status unavailable · Tap to check" }
            return subtitle(for: session.status, queuePosition: session.queuePosition)
        }
        return "Check cloud session"
    }

    private func subtitle(for status: Int, queuePosition: Int?) -> String {
        switch status {
        case 3:
            guard store.supportsEmbeddedStreamer else { return "Ready on another platform" }
            return "Ready to return"
        case 2:
            return "Ready to connect"
        default:
            if let queue = queuePosition {
                return queue == 1 ? "Next in queue" : "Queue #\(queue)"
            }
            return "Queued"
        }
    }

    var body: some View {
        HStack(spacing: 12) {
            Button {
                Haptics.light()
                store.jumpBackToSession()
            } label: {
                HStack(spacing: 10) {
                    if store.activeSession != nil && store.sessionAvailability == .checking {
                        ProgressView().controlSize(.small)
                    } else {
                        Circle()
                            .fill(statusColor)
                            .frame(width: 10, height: 10)
                    }
                    VStack(alignment: .leading, spacing: 1) {
                        Text(title)
                            .font(.caption.bold())
                            .lineLimit(1)
                        Group {
                            if store.sessionAvailability == .available,
                               let session = store.activeSession, session.status == 1,
                               let queuePosition = session.queuePosition, queuePosition > 1 {
                                Text("Queue #\(queuePosition)")
                                    .monospacedDigit()
                                    .numericQueueTransition(value: queuePosition, reduceMotion: reduceMotion)
                            } else {
                                Text(subtitle)
                            }
                        }
                        .font(.caption2)
                        .foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Image(systemName: "chevron.up")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(.secondary)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(store.isLaunchingSession || store.isEndingSession
                || (store.activeSession != nil && store.sessionAvailability == .checking))

            if let session = store.activeSession {
                Button(role: .destructive) {
                    Haptics.medium()
                    pendingEnd = .current(session)
                } label: {
                    Image(systemName: "stop.fill")
                        .font(.caption.bold())
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                        .foregroundStyle(.red)
                }
                .buttonStyle(.borderless)
                .accessibilityLabel("End Cloud Session")
                .disabled(store.isEndingSession)
            }
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .background(.regularMaterial, in: shape)
        .overlay {
            shape.strokeBorder(
                Color.primary.opacity(contrast == .increased ? 0.65 : 0.28),
                lineWidth: contrast == .increased ? 2 : 1
            )
            .allowsHitTesting(false)
        }
        .animation(reduceMotion ? nil : OpenNOWMotion.standard, value: subtitle)
        .confirmationDialog(
            pendingEnd?.title ?? "End Cloud Session?",
            isPresented: Binding(get: { pendingEnd != nil }, set: { if !$0 { pendingEnd = nil } }),
            titleVisibility: .visible,
            presenting: pendingEnd
        ) { target in
            Button(target.actionTitle, role: .destructive) {
                guard target.matches(activeSession: store.activeSession, remoteSessions: store.resumableSessions) else {
                    pendingEnd = nil
                    return
                }
                pendingEnd = nil
                Task { await store.endSession() }
            }
            Button("Keep Session", role: .cancel) { pendingEnd = nil }
        } message: { target in
            Text(target.message)
        }
    }
}

/// The default accent, and the fallback for views that have not yet been migrated to
/// `@Environment(\.openNowAccent)`. Now matches the Android build's default (`#6AF0A0`); the
/// previous olive is still available to users as the "Classic" accent in Settings → Interface.
///
/// New code should read the environment instead, so the user's choice is honoured. The root
/// applies `.tint()` from the same value, which already carries most system controls.
let brandAccent = UIAccent.openNow.color

/// Gradient built from the accent so it tracks the user's choice where it is used dynamically.
func brandGradient(for accent: UIAccent) -> LinearGradient {
    LinearGradient(
        colors: [accent.color, accent.color.opacity(0.55)],
        startPoint: .topLeading,
        endPoint: .bottomTrailing
    )
}

let brandGradient = LinearGradient(
    colors: [UIAccent.openNow.color, Color(hex: 0x00B78C)],
    startPoint: .topLeading,
    endPoint: .bottomTrailing
)

var appBackground: some View {
    ZStack {
        #if os(tvOS)
        Color.black
        #else
        Color(.systemBackground)
        #endif
    }
    .ignoresSafeArea()
}

#Preview {
    ContentView()
        .environmentObject(OpenNOWStore())
}
