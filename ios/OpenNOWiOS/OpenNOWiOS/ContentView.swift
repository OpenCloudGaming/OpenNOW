import SwiftUI

#if canImport(UIKit)
import UIKit
#endif

#if DEBUG
/// Launch arguments that change how the whole app renders, for screenshots and checks.
/// `--opennow-appearance=light|dark` overrides `appTheme` for the run without saving it, and
/// `--opennow-theme-pack=<ThemePack id>` (for example `kraft`) does the same for `themePack`;
/// `--opennow-dynamic-type=<DynamicTypeSize case>` (for example `accessibility3`) fixes the
/// text size. Both are applied by `openNowTheme(_:)`. `--opennow-components-preview` shows the
/// design-system gallery (`OpenNOWComponentGallery`).
///
/// Shell previews: `--opennow-tab=home|library|store|settings` opens `MainTabView` on that tab
/// with the preview catalog and a preview account; `--opennow-active-session-preview=queue|ready`
/// adds a running session without the queue overlay, so the chip, the Home dot and the sidebar
/// card show; `--opennow-settings-route=<SettingsRouteTarget>` opens that Settings page after
/// launch (with `--opennow-tab` or `--opennow-settings-preview`).
///
/// Console previews: `--opennow-console-page=home|library|store|settings|details` shows
/// `ConsoleShellView` on that page, and `--opennow-console-preview` shows it on Home;
/// `--opennow-controller-preview` treats a controller as connected, so hints and Xbox glyphs
/// show (and the stream controls preview draws the console drawer); `--opennow-console-home-state=edit|move` opens the
/// Edit Home tile sheet, or move mode, on console Home's first tile.
///
/// `--opennow-login-preview` shows the sign-in screen signed out; `=code` shows it waiting on a
/// device code, and `=failed` after a failed attempt.
///
/// Per-game stream settings: `--opennow-details-preview` shows the touch details sheet for the
/// first preview game; add `--opennow-details-stream-settings` to show its stream settings in
/// place of the details. `--opennow-console-page=details --opennow-console-details-state=stream-settings` (or
/// `=stream-setting` for the Resolution choices) shows console Details' Stream settings sheet.
/// `--opennow-custom-stream-preview` gives that game its own settings in memory, so the Custom
/// markers show; any settings save in that run stores them too (Reset for the game removes them).
enum OpenNOWDebugLaunchOptions {
    static let appearance: AppThemeMode? = value(for: "--opennow-appearance").flatMap(AppThemeMode.init(rawValue:))

    static let themePack: String? = value(for: "--opennow-theme-pack")

    static let tab: OpenNOWTab? = value(for: "--opennow-tab").flatMap(OpenNOWTab.init(rawValue:))

    static let activeSessionPreview: String? = value(for: "--opennow-active-session-preview")

    static let settingsRoute: SettingsRouteTarget? = value(for: "--opennow-settings-route")
        .flatMap(SettingsRouteTarget.init(rawValue:))

    static let consolePage: ConsolePage? = value(for: "--opennow-console-page").flatMap(ConsolePage.init(rawValue:))
        ?? (ProcessInfo.processInfo.arguments.contains("--opennow-console-preview") ? .home : nil)

    static let controllerPreview = ProcessInfo.processInfo.arguments.contains("--opennow-controller-preview")

    /// "" for the bare flag, otherwise the state after `=`.
    static let loginPreview: String? = ProcessInfo.processInfo.arguments.contains("--opennow-login-preview")
        ? "" : value(for: "--opennow-login-preview")

    static let dynamicTypeSize: DynamicTypeSize? = value(for: "--opennow-dynamic-type").flatMap { name in
        DynamicTypeSize.allCases.first { String(describing: $0) == name }
    }

    private static func value(for name: String) -> String? {
        ProcessInfo.processInfo.arguments
            .first { $0.hasPrefix(name + "=") }
            .map { String($0.dropFirst(name.count + 1)) }
    }
}
#endif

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
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-components-preview") {
                OpenNOWComponentGallery()
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-intro-preview") {
                IntroSetupView(onFinish: {})
            } else if let loginState = OpenNOWDebugLaunchOptions.loginPreview {
                LoginView()
                    .task { store.installDebugLoginPreview(loginState) }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-touch-layout-preview") {
                NativeStreamTouchLayoutPreview()
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-stream-controls-preview") {
                NativeStreamControlsPreview()
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-settings-preview") {
                // Inside the real shell: Settings lays out differently beside the iPad sidebar
                // than it does alone, and alone is not how anyone sees it.
                MainTabView(initialPage: .store)
                    .task {
                        store.installDebugStorePreview()
                        installDebugShellExtras()
                    }
            } else if let page = OpenNOWDebugLaunchOptions.consolePage {
                ConsoleShellPreview(page: page, controllerPreview: OpenNOWDebugLaunchOptions.controllerPreview)
                    .task {
                        store.installDebugLibraryPreview()
                        let games = OpenNOWStore.debugStorePreviewGames
                        store.settings.favoriteGameIds = games.map(\.id)
                        // One wide tile, so console Home shows both sizes (§12 step 3d).
                        store.settings.homeTileSizes = [catalogStableGameKey(games[0]): OpenNOWGameTile.Size.wide.rawValue]
                        installDebugShellExtras()
                    }
            } else if OpenNOWDebugLaunchOptions.tab != nil {
                MainTabView(initialPage: .store)
                    .task {
                        store.installDebugLibraryPreview()
                        installDebugShellExtras()
                    }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-session-report-preview") {
                MainTabView(initialPage: .store)
                    .task {
                        store.installDebugStorePreview()
                        if ProcessInfo.processInfo.arguments.contains(where: { $0.hasPrefix("--opennow-report-") }) {
                            store.installDebugSessionReportAfterStreamPreview()
                        } else {
                            store.installDebugSessionReportPreview()
                        }
                    }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-store-preview") {
                HomeView()
                    .environmentObject(previewControllerShortcuts)
                    .task {
                        store.installDebugStorePreview()
                    }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-server-picker-preview") {
                PrintedWasteQueueView(game: OpenNOWStore.debugStorePreviewGames[0]) { _ in }
            } else if ProcessInfo.processInfo.arguments.contains("--opennow-details-preview") {
                GameLaunchDetailsSheet(game: OpenNOWStore.debugStorePreviewGames[0]) { _ in }
                    .task { store.installDebugGameStreamOverridePreview() }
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
            // Settings are loaded with the store, so Start in console mode is read during the
            // splash and the first shell drawn is already the right one.
            ConsoleModeController.shared.considerStartup(ConsoleModeController.Options(store.settings))
            #if DEBUG
            guard debugQueuePreviewPosition == nil,
                  !ProcessInfo.processInfo.arguments.contains("--opennow-intro-preview"),
                  OpenNOWDebugLaunchOptions.loginPreview == nil,
                  !ProcessInfo.processInfo.arguments.contains("--opennow-components-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-store-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-stream-controls-preview"),
                  !ProcessInfo.processInfo.arguments.contains("--opennow-settings-preview"),
                  OpenNOWDebugLaunchOptions.tab == nil,
                  OpenNOWDebugLaunchOptions.consolePage == nil,
                  !ProcessInfo.processInfo.arguments.contains("--opennow-session-report-preview"),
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
    /// `--opennow-active-session-preview` and `--opennow-settings-route`, on top of a shell preview.
    private func installDebugShellExtras() {
        if let route = OpenNOWDebugLaunchOptions.settingsRoute {
            store.pendingSettingsRoute = route
        }
        if let kind = OpenNOWDebugLaunchOptions.activeSessionPreview {
            store.installDebugActiveSessionPreview(ready: kind == "ready")
        }
    }

    private var debugQueuePreviewPosition: Int? {
        ProcessInfo.processInfo.arguments
            .first(where: { $0.hasPrefix("--opennow-queue-preview=") })
            .flatMap { Int($0.split(separator: "=", maxSplits: 1).last ?? "") }
            .map { max(1, $0) }
    }
    #endif
}

/// First-run choices follow Android's welcome, appearance, streaming, play, recap and service
/// notice order. Settings are written as they are picked so the appearance preview is real.
///
/// The brand lockup and Skip setup head the page, as on desktop, over `face` step dots (18 × 6
/// for the current step, 6 × 6 for the rest) and the step counter. Back and Continue sit in a
/// footer pinned under the scrolling step (§6.10).
struct IntroSetupView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.openNowTheme) private var theme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @State private var step = Step.welcome
    let onFinish: () -> Void

    private enum Step: Int, CaseIterable {
        case welcome, appearance, streaming, play, ready, geforceNow

        var title: String {
            switch self {
            case .welcome: return "Welcome to OpenNOW"
            case .appearance: return "Make it yours"
            case .streaming: return "Choose your stream"
            case .play: return "Play your way"
            case .ready: return "Ready when you are"
            case .geforceNow: return "Your GeForce NOW account"
            }
        }

        var subtitle: String {
            switch self {
            case .welcome: return "Your games, ready wherever you are."
            case .appearance: return "A few details make the library feel like yours."
            case .streaming: return "Start with a profile that fits your connection."
            case .play: return "Choose how touch input and the stream status appear."
            case .ready: return "You can change every choice later in Settings."
            case .geforceNow: return "OpenNOW uses your own GeForce NOW membership."
            }
        }

        var symbol: String {
            switch self {
            case .welcome: return "sparkles.tv"
            case .appearance: return "paintpalette"
            case .streaming: return "video.badge.waveform"
            case .play: return "hand.tap"
            case .ready: return "checkmark.seal"
            case .geforceNow: return "person.crop.circle.badge.checkmark"
            }
        }
    }

    var body: some View {
        ZStack {
            OpenNOWScreenBackground(settings: store.settings)
            ScrollView {
                VStack(alignment: .leading, spacing: 26) {
                    header
                    stepContent
                        .id(step)
                        .transition(reduceMotion ? .opacity : .asymmetric(
                            insertion: .opacity.combined(with: .move(edge: .trailing)),
                            removal: .opacity.combined(with: .move(edge: .leading))
                        ))
                }
                .frame(maxWidth: 680, alignment: .topLeading)
                .padding(.horizontal, 24)
                .padding(.vertical, 28)
                .frame(maxWidth: .infinity)
            }
            .safeAreaInset(edge: .bottom, spacing: 0) { footer }
        }
        .onChangeCompat(of: store.settings) { _ in store.persistSettings() }
    }

    private var stepCounter: some View {
        Text("\(step.rawValue + 1) of \(Step.allCases.count)")
            .font(.openNow.monoSubtitle)
            .tracking(OpenNOWTracking.monoSubtitle)
            .foregroundStyle(theme.textMuted)
            .lineLimit(1)
            .accessibilityLabel("Step \(step.rawValue + 1) of \(Step.allCases.count)")
    }

    /// The current step's dot is 18 × 6 and the others 6 × 6, all in `face`. They repeat the
    /// counter beside them, so VoiceOver reads only the counter.
    private var stepDots: some View {
        HStack(spacing: 6) {
            ForEach(Step.allCases, id: \.rawValue) { candidate in
                Capsule()
                    .fill(candidate == step ? theme.face : theme.face.opacity(0.3))
                    .frame(width: candidate == step ? 18 : 6, height: 6)
            }
        }
        .animation(OpenNOWMotionToken.focus.animation(reduceMotion: reduceMotion), value: step)
        .accessibilityHidden(true)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 18) {
            // Skip setup drops under the lockup when both no longer fit on one line, so the
            // brand name never breaks mid-word at accessibility text sizes.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 10) {
                    OpenNOWBrandLockup()
                    Spacer(minLength: 12)
                    skipButton
                }
                VStack(alignment: .leading, spacing: 4) {
                    OpenNOWBrandLockup()
                    skipButton
                }
            }
            .frame(minHeight: 44)
            HStack(spacing: 12) {
                stepDots
                stepCounter
                Spacer(minLength: 0)
            }
            // At accessibility sizes the icon tile sits above the title so the title gets the full
            // width and long words such as "OpenNOW" do not break mid-word.
            stepHeadingLayout {
                Image(systemName: step.symbol)
                    .font(.system(size: 25, weight: .medium))
                    .foregroundStyle(theme.focus)
                    .frame(width: 56, height: 56)
                    .background(theme.focus.opacity(0.13), in: RoundedRectangle(cornerRadius: 17))
                VStack(alignment: .leading, spacing: 5) {
                    Text(step.title)
                        .font(.openNow.heroTitle)
                        .tracking(OpenNOWTracking.heroTitle)
                        .foregroundStyle(theme.label)
                        .accessibilityAddTraits(.isHeader)
                    Text(step.subtitle)
                        .font(.openNow.body)
                        .foregroundStyle(theme.textMuted)
                }
            }
        }
    }

    private var stepHeadingLayout: AnyLayout {
        dynamicTypeSize.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 14))
            : AnyLayout(HStackLayout(alignment: .top, spacing: 16))
    }

    @ViewBuilder private var stepContent: some View {
        switch step {
        case .welcome:
            introCard {
                Text("One library. Your favourite games.")
                    .font(.openNow.shelfHeading)
                Text("Browse your GeForce NOW library, choose a server when it matters, and keep an eye on the queue while your rig gets ready.")
                    .foregroundStyle(theme.textMuted)
                Label("A quick setup, then you’re in.", systemImage: "checkmark.circle.fill")
                    .font(.openNow.rowTitle)
                    .foregroundStyle(theme.focus)
            }
        case .appearance:
            introCard {
                Text("Theme").font(.openNow.rowTitle)
                OpenNOWThemePackPicker(selection: $store.settings.themePackChoice)
                Text("Accent").font(.openNow.rowTitle)
                OpenNOWValuePill(value: store.settings.accentChoice.label, accessibilityLabel: "Accent") {
                    Picker("Accent", selection: $store.settings.accentChoice) {
                        ForEach(ThemeAccentChoice.allCases) { choice in
                            Text(choice.label).tag(choice)
                        }
                    }
                }
                Text("Background").font(.openNow.rowTitle)
                // A custom photo is chosen in Settings; offer it here only once one exists.
                OpenNOWSegmented(selection: $store.settings.background,
                                 options: AppBackgroundStyle.allCases.filter {
                                     $0 != .custom || store.settings.background == .custom
                                         || store.settings.catalogWallpaperFilename != nil
                                 }.map { OpenNOWOption(value: $0, label: $0.label) },
                                 accessibilityLabel: "Background")
            }
        case .streaming:
            introCard {
                Text("Stream profile").font(.openNow.rowTitle)
                ForEach([StreamPreset.recommended, .high, .lowDataSaver, .custom]) { preset in
                    OpenNOWChoiceTile(title: preset.label, detail: preset.detail,
                                      isSelected: store.settings.streamPreset == preset) {
                        store.settings = StreamSettingsResolver.settings(
                            store.settings, applying: preset,
                            membershipTier: store.subscription?.membershipTier
                        )
                        store.persistSettings()
                    }
                }
            }
        case .play:
            introCard {
                Toggle("Finger mouse", isOn: $store.settings.fingerMouseEnabled)
                if store.settings.fingerMouseEnabled {
                    Toggle("Tap clicks where you touch", isOn: $store.settings.touch.mouseDirectClick)
                }
                Toggle("Show stream status", isOn: $store.settings.showStatsOverlay)
                Text("The iPhone time and system indicators stay visible during play.")
                    .font(.openNow.caption).foregroundStyle(theme.textMuted)
                consoleModeRows
            }
            .toggleStyle(.openNow)
        case .ready:
            introCard {
                summaryRow("Theme", value: ThemePack.pack(id: store.settings.themePack).name)
                summaryRow("Appearance", value: store.settings.accentChoice.label)
                summaryRow("Streaming", value: store.settings.streamPreset.label)
                summaryRow("Touch", value: store.settings.fingerMouseEnabled ? "Finger mouse" : "Off")
                summaryRow("Stream status", value: store.settings.showStatsOverlay ? "Visible" : "Hidden")
                Text("You can revisit these choices any time in Settings.")
                    .font(.openNow.caption).foregroundStyle(theme.textMuted)
            }
        case .geforceNow:
            introCard {
                Text("GeForce NOW provides the games and cloud rigs. OpenNOW is a client for the account you bring.")
                    .foregroundStyle(theme.textMuted)
                if let subscription = store.subscription {
                    Label(subscription.isGamePlayAllowed ? "Membership ready for gameplay" : "Choose a GeForce NOW membership to start games",
                          systemImage: subscription.isGamePlayAllowed ? "checkmark.circle.fill" : "info.circle.fill")
                        .foregroundStyle(subscription.isGamePlayAllowed ? theme.successText : theme.warningText)
                } else {
                    Label("Membership could not be verified yet. You can browse, then check again before playing.",
                          systemImage: "info.circle")
                        .foregroundStyle(theme.textMuted)
                }
                Button("Check membership again") {
                    Task { await store.refreshCatalog() }
                }
                .buttonStyle(.openNowSecondary)
            }
        }
    }

    /// The three console mode rows (§5.1, §6.10), with Settings' copy. Console mode shows on
    /// iPad, and on iPhone only in landscape, which the note says.
    @ViewBuilder private var consoleModeRows: some View {
        VStack(alignment: .leading, spacing: 4) {
            OpenNOWSectionHeader("Console mode")
            #if canImport(UIKit)
            if UIDevice.current.userInterfaceIdiom == .phone {
                Text("Landscape only")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }
            #endif
        }
        .padding(.top, 4)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
        Toggle(isOn: $store.settings.launchInConsoleMode) {
            OpenNOWSettingLabel("Start in console mode",
                                description: "Remember this choice for the next time OpenNOW launches")
        }
        Toggle(isOn: $store.settings.switchToConsoleOnPad) {
            OpenNOWSettingLabel("Enter console mode when a controller is the only input",
                                description: "Ignored while you have touched the screen in the last 30 seconds")
        }
        Toggle(isOn: $store.settings.leaveConsoleOnTouch) {
            OpenNOWSettingLabel("Leave console mode on touch",
                                description: "Keeps your place in the grid when the shell swaps")
        }
    }

    private func introCard<Content: View>(@ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 16, content: content)
            .font(.openNow.body)
            .foregroundStyle(theme.label)
            .tint(theme.focus)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(20)
            .openNowGlass(radius: OpenNOWRadius.drawer, strong: true)
    }

    private func summaryRow(_ title: String, value: String) -> some View {
        HStack {
            Text(title).foregroundStyle(theme.textMuted)
            Spacer()
            Text(value).font(.openNow.rowTitle)
        }
    }

    /// Back and Continue, pinned under the step on a `shell` bar with a 1 pt seam. Continue takes
    /// the rest of the row; when large text leaves no room, both stack full width. The bar is
    /// opaque, as the page header is: at `glassStrong` the theme tiles scrolling under it read
    /// through around the buttons.
    private var footer: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 12) {
                if step != .welcome { backButton(fullWidth: false) }
                continueButton(fullWidth: true)
            }
            VStack(spacing: 10) {
                continueButton(fullWidth: true)
                if step != .welcome { backButton(fullWidth: true) }
            }
        }
        .frame(maxWidth: 680)
        .padding(.horizontal, 24)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity)
        .background {
            theme.shell
                .overlay(alignment: .top) {
                    Rectangle().fill(theme.seam).frame(height: 1)
                }
                .ignoresSafeArea(edges: .bottom)
        }
    }

    private func backButton(fullWidth: Bool) -> some View {
        Button { changeStep(to: Step(rawValue: step.rawValue - 1) ?? .welcome) } label: {
            Text("Back").frame(maxWidth: fullWidth ? .infinity : nil)
        }
        .buttonStyle(.openNowSecondary)
    }

    @ViewBuilder
    private var skipButton: some View {
        if step.rawValue < Step.geforceNow.rawValue {
            Button("Skip setup") { changeStep(to: .geforceNow) }
                .buttonStyle(.plain)
                .font(.openNow.button)
                .foregroundStyle(theme.textMuted)
                .minimumHitTarget()
        }
    }

    private func continueButton(fullWidth: Bool) -> some View {
        Button {
            if step == .geforceNow {
                store.persistSettings()
                onFinish()
            } else if let next = Step(rawValue: step.rawValue + 1) {
                store.persistSettings()
                changeStep(to: next)
            }
        } label: {
            Text(step == .geforceNow ? "Open Store" : step == .welcome ? "Get Started" : "Continue")
                .frame(maxWidth: fullWidth ? .infinity : nil)
        }
        .buttonStyle(.openNowPrimary)
    }

    private func changeStep(to next: Step) {
        withAnimation(reduceMotion ? nil : .easeInOut(duration: 0.26)) {
            step = next
        }
    }
}

private struct SplashView: View {
    @Environment(\.openNowTheme) private var theme

    var body: some View {
        ZStack {
            theme.shell
            VStack(spacing: 16) {
                BrandLogoView(size: 88)
                Text("OpenNOW")
                    .font(OpenNOWFont.nunito(34, .black, relativeTo: .largeTitle))
                    .tracking(OpenNOWTracking.heroTitle)
                    .foregroundStyle(theme.label)
                ProgressView()
                    .padding(.top, 8)
            }
        }
        .ignoresSafeArea()
    }
}

struct MainTabView: View {
    @Environment(\.openNowTheme) private var theme
    private typealias Tab = OpenNOWTab

    @EnvironmentObject private var store: OpenNOWStore
    @StateObject private var catalogControllerShortcuts = CatalogControllerShortcutCoordinator()
    /// Console mode (§5.2): whether it is wanted, the controller input that drives it (and the
    /// touch-mode Y shortcut), its focus engine and the controller it shows prompts for.
    @ObservedObject private var consoleMode = ConsoleModeController.shared
    @StateObject private var controllerInput = ConsoleControllerInput()
    @StateObject private var consoleNavigator = ConsoleFocusNavigator()
    @StateObject private var consoleHome = ConsoleHomeModel()
    @StateObject private var consoleLibrary = ConsoleLibraryModel()
    @StateObject private var consoleStore = ConsoleStoreModel()
    @StateObject private var consoleDetails = ConsoleDetailsModel()
    /// Console Settings' state; its section is touch Settings' too, so switching modes from
    /// Settings keeps the page.
    @StateObject private var consoleSettings = ConsoleSettingsModel()
    @StateObject private var consoleControllers: ConsoleControllerStatus
    @State private var consolePage: ConsolePage = .home
    /// Bumped per console page when its search should take focus.
    @State private var consoleSearchRequests: [ConsolePage: Int] = [:]
    @State private var consoleHintVisible = false
    @AppStorage("OpenNOW.iOS.consoleModeHintShown") private var consoleHintShown = false
    @State private var selectedTab: Tab
    @State private var streamerAutoRetryCount = 0
    @State private var presentedStreamerSession: ActiveSession?
    @State private var bugReportDeck: BugReportPreflightDeck?
    @State private var pendingBugReportDeck: BugReportPreflightDeck?
    @State private var sessionReportPresented = false
    /// Streams whose full-screen controller is up or still on its way out. UIKit refuses to
    /// present a sheet until the last one has finished leaving.
    @State private var streamerCovers = 0
    @State private var bugReportPresented = false
    @State private var sidebarVisibility: NavigationSplitViewVisibility = .all
    /// Bumped per tab when the pill's Search is used on it; the page focuses its search.
    @State private var searchRequests: [Tab: Int] = [:]
    /// Bumped per tab when its pill item is chosen again; the page pops to root or scrolls up.
    @State private var reselections: [Tab: Int] = [:]
    @State private var keyboardVisible = false
    /// The padded nav pill's measured height, kept clear at the bottom of every pill-shell page.
    @State private var pillHeight: CGFloat = 0
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    private static let maxStreamerAutoRetries = 3

    init(initialPage: AppLaunchPage) {
        #if DEBUG
        _consoleControllers = StateObject(wrappedValue: ConsoleControllerStatus(
            preview: OpenNOWDebugLaunchOptions.controllerPreview))
        #else
        _consoleControllers = StateObject(wrappedValue: ConsoleControllerStatus())
        #endif
        let initialTab: Tab
        switch initialPage {
        case .store:
            initialTab = .home
        case .library:
            initialTab = .library
        }
        #if DEBUG
        if ProcessInfo.processInfo.arguments.contains("--opennow-settings-preview") {
            _selectedTab = State(initialValue: .settings)
            return
        }
        if let tab = OpenNOWDebugLaunchOptions.tab {
            _selectedTab = State(initialValue: tab)
            return
        }
        #endif
        _selectedTab = State(initialValue: initialTab)
    }

    private var queueSurfaceAnimation: Animation {
        .spring(response: 0.42, dampingFraction: 0.86)
    }

    var body: some View {
        ZStack {
            if presentedStreamerSession == nil {
                tabSurface
                    .transition(.opacity)
            }

            if let session = presentedStreamerSession {
                streamerSurface(session: session)
                    .transition(.opacity)
            }
        }
        .animation(.easeInOut(duration: 0.28), value: store.showStreamLoading && !store.queueOverlayVisible)
        .animation(.easeInOut(duration: 0.2), value: presentedStreamerSession?.id)
        .background {
            // Every touch, for Leave console mode on touch and the 30 second grace (§5.2).
            ConsoleTouchObserver {
                consoleMode.noteTouch(consoleShown: showsConsole && presentedStreamerSession == nil)
            }
        }
        .onReceive(controllerInput.events) { handleControllerEvent($0) }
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
            consoleMode.considerStartup(ConsoleModeController.Options(store.settings))
            if showsConsole {
                shellSwapped(toConsole: true)
            } else {
                synchronizeControllerInput()
            }
            // MainTabView can be recreated by upstream auth/bootstrap state updates.
            // Reattach streamer overlay if store already has an active stream session.
            if let activeStream = store.streamSession {
                disableControllerInput()
                Self.dismissFocusedInput()
                presentedStreamerSession = activeStream
            }
        }
        .onChangeCompat(of: store.streamSession) { newValue in
            if let newValue {
                disableControllerInput()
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
            synchronizeControllerInput()
        }
        .onChangeCompat(of: selectedTab) { _ in
            synchronizeControllerInput()
        }
        .onChangeCompat(of: store.sessionManagementPresented) { _ in
            synchronizeControllerInput()
        }
        .onChangeCompat(of: store.queueOverlayVisible) { isVisible in
            if isVisible {
                Self.dismissFocusedInput()
            }
            synchronizeControllerInput()
        }
        .onChangeCompat(of: ConsoleModeController.Options(store.settings)) { options in
            consoleMode.update(options)
            synchronizeControllerInput()
        }
        .onChangeCompat(of: showsConsole) { shown in
            shellSwapped(toConsole: shown)
        }
        .onChangeCompat(of: store.pendingSettingsRoute) { route in
            // Switching the tab is this view's job; pushing to the right page inside Settings is
            // SettingsView's. It clears the request once it has consumed it.
            guard route != nil else { return }
            selectedTab = .settings
        }
        .onDisappear {
            disableControllerInput()
        }
    }

    /// Console mode applies on an iPad, or an iPhone in landscape (§5.2).
    private var consoleEligible: Bool {
        ConsoleModeController.isEligible(idiom: UIDevice.current.userInterfaceIdiom,
                                         verticalSizeClass: verticalSizeClass)
    }

    private var showsConsole: Bool {
        consoleMode.prefersConsole && consoleEligible
    }

    /// A stream runs in landscape on iPhone, so console mode applies to it on every device that
    /// can show console mode at all, even when the stream was started in portrait.
    private var streamsInConsoleMode: Bool {
        consoleMode.prefersConsole
            && ConsoleModeController.isEligible(idiom: UIDevice.current.userInterfaceIdiom, verticalSizeClass: .compact)
    }

    private var tabSurface: some View {
        // The split view needs room both ways (§4.1). Splitting on size class rather than
        // device also covers Slide Over and Stage Manager, where an iPad is compact, and Plus
        // and Pro Max phones in landscape, which are regular wide but compact tall.
        Group {
            if showsConsole {
                consoleSurface
            } else {
                switch OpenNOWShellLayout(horizontal: horizontalSizeClass, vertical: verticalSizeClass) {
                case .split: sidebarSurface
                case .pill: pillSurface
                }
            }
        }
        .environmentObject(catalogControllerShortcuts)
        .overlay {
            ZStack {
                if store.queueOverlayVisible {
                    StreamLoadingView(coversBottomBar: true)
                        .environmentObject(store)
                        .ignoresSafeArea()
                        .zIndex(1000)
                        .transition(queueOverlayTransition)
                }
            }
        }
        .animation(queueSurfaceAnimation, value: store.queueOverlayVisible)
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
        .sheet(item: Binding(
            get: { streamerCovers == 0 ? store.sessionReport : nil },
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
            // Large only: the score, the chart and the suggestions are one read, not a peek.
            .presentationDetents([.large])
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

    private var sessionSummary: SessionStatusSummary? {
        SessionStatusSummary(store: store)
    }

    /// A `TabView` whose bar is hidden, so UIKit still has its tab bar controller, with the
    /// floating pill over its bottom edge. Every page, root or pushed, gets the padded pill's
    /// measured height as extra bottom safe area (`OpenNOWNavPillClearance`), so its scroll view
    /// ends above the pill; none while the keyboard hides the pill.
    private var pillSurface: some View {
        TabView(selection: $selectedTab) {
            ForEach(Tab.allCases) { tab in
                destination(for: tab)
                    .background(OpenNOWNavPillClearance(bottom: keyboardVisible ? 0 : pillHeight))
                    .toolbar(.hidden, for: .tabBar)
                    .tabItem { Text(tab.title) }
                    .tag(tab)
            }
        }
        .tint(theme.focus)
        .overlay(alignment: .bottom) {
            if !keyboardVisible {
                OpenNOWNavPill(selection: selectedTab, session: sessionSummary,
                               onSelect: select, onSearch: requestSearch,
                               onConsoleMode: consoleEligible ? { chooseConsole(true) } : nil)
                    .frame(maxWidth: .infinity)
                    .padding(.horizontal, 12)
                    .padding(.top, OpenNOWNavPill.outerTopPadding)
                    .padding(.bottom, OpenNOWNavPill.outerBottomPadding)
                    .background {
                        GeometryReader { proxy in
                            Color.clear.preference(key: OpenNOWNavPillHeightKey.self, value: proxy.size.height)
                        }
                    }
                    .transition(.opacity)
            }
        }
        .onPreferenceChange(OpenNOWNavPillHeightKey.self) { pillHeight = $0 }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            keyboardVisible = true
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            keyboardVisible = false
        }
    }

    private var sidebarSurface: some View {
        NavigationSplitView(columnVisibility: $sidebarVisibility) {
            OpenNOWSidebar(selection: $selectedTab, session: sessionSummary,
                           onOpenAccount: { store.pendingSettingsRoute = .account },
                           onCollapse: { sidebarVisibility = .detailOnly },
                           onConsoleMode: consoleEligible ? { chooseConsole(true) } : nil)
            .navigationSplitViewColumnWidth(232)
        } detail: {
            destination(for: selectedTab)
                // Each tab owns a different navigation path. Replacing the detail without a
                // new identity lets the split column compare Settings paths with another tab's.
                .id(selectedTab)
                // With the sidebar hidden, the system puts its toggle at the header's leading edge.
                .environment(\.openNowHeaderLeadingInset, sidebarVisibility == .detailOnly ? 56 : 0)
        }
        .navigationSplitViewStyle(.balanced)
        .tint(theme.focus)
    }

    private var consoleSurface: some View {
        ConsoleShellView(page: $consolePage, controllers: consoleControllers, navigator: consoleNavigator,
                         home: consoleHome, searchRequests: consoleSearchRequests,
                         library: consoleLibrary, storePage: consoleStore, details: consoleDetails,
                         settings: consoleSettings) {
            chooseConsole(false)
        }
        .overlay(alignment: .bottom) {
            if consoleHintVisible {
                // Just above the nav pill, clear of the page title and the pill.
                let metrics = ConsoleMetrics.current
                ConsoleModeHintToast()
                    .padding(.bottom, metrics.bottomMargin + metrics.navPillHeight + 12)
                    .transition(.opacity)
            }
        }
    }

    // MARK: Console mode

    /// The pill's or sidebar's Console mode, the console pill's Touch mode, or B on Home. Like
    /// desktop's `requestConsoleSurface`, it switches at once and saves the choice as Start in
    /// console mode for the next launch.
    private func chooseConsole(_ console: Bool) {
        consoleMode.choose(console: console, saving: &store.settings)
        // Settings saves its own edits; this choice is made outside it.
        store.persistSettings()
    }

    /// Keeps the place across the swap (`DesktopSettingsConsolePage.qml`): the console opens on
    /// the tab's page, and touch returns to the page console mode was on. The first entry on
    /// an install shows the hint (§5.2).
    private func shellSwapped(toConsole console: Bool) {
        if console {
            consolePage = ConsolePage(selectedTab)
            if !consoleHintShown {
                consoleHintShown = true
                showConsoleHint()
            }
        } else {
            selectedTab = consolePage.tab
            consoleHintVisible = false
        }
        synchronizeControllerInput()
    }

    private func showConsoleHint() {
        let reduceMotion = UIAccessibility.isReduceMotionEnabled
        withAnimation(OpenNOWMotionToken.sheetIn.animation(reduceMotion: reduceMotion)) { consoleHintVisible = true }
        UIAccessibility.post(notification: .announcement, argument: ConsoleModeHintToast.message)
        DispatchQueue.main.asyncAfter(deadline: .now() + 5) {
            withAnimation(OpenNOWMotionToken.sheetOut.animation(reduceMotion: reduceMotion)) { consoleHintVisible = false }
        }
    }

    /// Controller input: any of it may switch to console mode first (and then does nothing
    /// more, so the press that switched never also acts); in touch mode Y is the focused card's
    /// shortcut; in console mode it goes to the console's map (§5.5).
    private func handleControllerEvent(_ event: ConsoleControllerEvent) {
        let wasShown = showsConsole
        consoleMode.noteControllerInput()
        guard wasShown else {
            if !showsConsole, event == .press(.y), catalogControllerShortcuts.isEnabled {
                catalogControllerShortcuts.handle(.y)
            }
            return
        }
        // The server picker, a launch conflict or the share sheet Details put up holds it too, as
        // does a system sheet from Settings (Report a Problem, Add Account).
        if consoleDetails.holdsControllerInput || store.pendingLaunchConflict != nil
            || store.pendingLaunchInputChoice != nil
            || (consolePage == .settings && consoleSettings.holdsControllerInput) {
            return
        }
        // A side sheet holds the controller (`ConsoleChoiceSheet.qml`, `ConsoleFilterSheet.qml`):
        // the D-pad moves through its options, A chooses, B goes back or closes it and X is the
        // sheet's own action (Filter & sort's Reset all); nothing else acts underneath.
        if consoleNavigator.region == .sheet {
            switch event {
            case .move(let direction): consoleNavigator.move(direction)
            case .press(.a): consoleNavigator.activate()
            case .press(.b): consoleNavigator.dismissSheet()
            case .press(.x): consoleNavigator.context()
            case .press: break
            }
            return
        }
        // A picked-up Home tile takes the D-pad, A and B.
        if consolePage == .home, consoleHome.handleMove(event, store: store) {
            return
        }
        // Library's search field holds the controller while it takes text, as desktop's keyboard
        // does: A or B hands focus back to the grid.
        if consolePage == .library, consoleLibrary.isSearching {
            if event == .press(.a) || event == .press(.b) {
                consoleLibrary.endSearch(navigator: consoleNavigator)
            }
            return
        }
        switch event {
        case .move(let direction):
            // Library and Store grids move by index, so focus reaches rows not built yet.
            let moved: Bool
            switch consolePage {
            case .library:
                moved = consoleLibrary.grid.move(direction, ids: consoleLibrary.posterIDs, navigator: consoleNavigator)
            case .store:
                moved = consoleStore.grid.move(direction, ids: consoleStore.posterIDs(store: store),
                                               navigator: consoleNavigator)
            case .settings:
                // The sections and rows panes, and Left / Right on a value (`SettingsScreen.qml`).
                moved = consoleSettings.move(direction, navigator: consoleNavigator)
            default:
                moved = false
            }
            if !moved { consoleNavigator.move(direction) }
        case .press(.a):
            consoleNavigator.activate()
        case .press(.x):
            // Home: Edit tile. Library: details, as A (`LibraryScreen.qml:168-170`). Details: the
            // game's own stream settings, wherever focus is.
            if consolePage == .details {
                consoleDetails.openStreamSettings(navigator: consoleNavigator)
            } else {
                consoleNavigator.context()
            }
        case .press(.menu):
            // Menu has a page action only where desktop gives one (§5.5): Edit tile on Home,
            // Library options on Details.
            if consolePage == .home {
                consoleNavigator.context()
            } else if consolePage == .details {
                consoleDetails.openOptions(navigator: consoleNavigator)
            }
        case .press(.lb):
            consolePage = consolePage.cycled(-1)
            consoleNavigator.focusPage()
        case .press(.rb):
            consolePage = consolePage.cycled(1)
            consoleNavigator.focusPage()
        case .press(.b):
            switch consolePage {
            case .home: chooseConsole(false)
            case .details: consolePage = consoleDetails.returnPage
            // Settings: a subpage goes back, the rows go to the sections, the sections go Home.
            case .settings where consoleSettings.back(navigator: consoleNavigator): break
            default: consolePage = .home
            }
        case .press(.y):
            // Y on Home goes to Library with its search focused (`Main.qml:995-1001`). The
            // request is sent after the switch, so the page is listening for it.
            if consolePage == .home {
                consolePage = .library
                consoleNavigator.focusPage()
                DispatchQueue.main.async { consoleSearchRequests[.library, default: 0] += 1 }
            } else if consolePage == .details {
                // Details: Pin to Home / Remove from Home, wherever focus is (`GameDetailScreen.qml:51-53`).
                consoleDetails.togglePin(store: store)
            } else {
                // Library: Pin to Home / Remove from Home on the focused poster.
                consoleNavigator.secondary()
            }
        case .press(.view):
            // View on Library is Search (`LibraryScreen.qml:163-164`).
            if consolePage == .library {
                consoleNavigator.focusPage()
                consoleSearchRequests[.library, default: 0] += 1
            }
        }
    }

    private func select(_ tab: Tab) {
        if tab == selectedTab {
            reselections[tab, default: 0] += 1
        } else {
            selectedTab = tab
        }
    }

    /// The pill's Search acts on the page that is showing (§3). Home has no search of its own, so
    /// it goes to Library's, as console Y does on desktop.
    private func requestSearch() {
        if selectedTab == .home {
            open(.library, focusSearch: true)
        } else {
            searchRequests[selectedTab, default: 0] += 1
        }
    }

    private func open(_ tab: Tab, focusSearch: Bool) {
        selectedTab = tab
        guard focusSearch else { return }
        // After the switch, so a page shown for the first time is listening for the request.
        DispatchQueue.main.async {
            searchRequests[tab, default: 0] += 1
        }
    }

    @ViewBuilder
    private func destination(for tab: Tab) -> some View {
        Group {
            switch tab {
            case .home: HomeView()
            case .library: LibraryView()
            case .store: BrowseView()
            case .settings: SettingsView().environment(\.openNowSettingsCategory, $consoleSettings.category)
            }
        }
        .environment(\.openNowSearchRequest, searchRequests[tab] ?? 0)
        .environment(\.openNowTabReselection, reselections[tab] ?? 0)
        .environment(\.openNowOpenTab, OpenNOWOpenTabAction { open($0, focusSearch: $1) })
    }

    private func streamerSurface(session: ActiveSession) -> some View {
        NativeStreamPresentation(onCoverChange: { up in streamerCovers = max(0, streamerCovers + (up ? 1 : -1)) }) {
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
                store.confirmInStreamQualityChange()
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
                store.rollBackUnconfirmedInStreamQualityChange()
                store.dismissStreamer()
            },
            onEndSession: {
                // The drawer's End session…, after its confirmation: the cloud session ends too.
                presentedStreamerSession = nil
                streamerAutoRetryCount = 0
                store.rollBackUnconfirmedInStreamQualityChange()
                Task { await store.endSession() }
            },
            onRetry: {
                presentedStreamerSession = nil
                streamerAutoRetryCount += 1
                store.rollBackUnconfirmedInStreamQualityChange()
                store.dismissStreamer(reconnecting: true)
                store.scheduleStreamerReopen()
            },
            // Read when a retry is due: the count resets once a reopened stream settles.
            retryBudgetLeft: { streamerAutoRetryCount < Self.maxStreamerAutoRetries },
            onReopen: {
                presentedStreamerSession = nil
                store.dismissStreamer(reconnecting: true)
                store.scheduleStreamerReopen()
            },
            onVideoRequest: { resolution, fps in
                store.requestVideoOnNextReopen(resolution: resolution, fps: fps)
            }
        )
        .ignoresSafeArea()
        .environmentObject(store)
        .openNowTheme(store.settings)
        // The drawer takes console metrics and focus frames while console mode is on (§12 step 3h).
        .environment(\.openNowShellMode, streamsInConsoleMode ? .console : .touch)
        .environment(\.openNowConsoleMetrics, ConsoleMetrics.current)
        }
        .ignoresSafeArea()
        .id(session.id)
        .zIndex(3000)
        .onAppear {
            disableControllerInput()
        }
    }

    /// Controller input runs only while nothing covers the shell: no stream, queue or session
    /// sheet. Within that, it listens on the catalog tabs (the Y shortcut), in console mode, and
    /// everywhere while automatic switching is on.
    private func synchronizeControllerInput() {
        let catalogTabSelected = selectedTab == .home || selectedTab == .library || selectedTab == .store
        let shellFree = presentedStreamerSession == nil && !store.queueOverlayVisible
            && !store.sessionManagementPresented
        consoleMode.setStreaming(presentedStreamerSession != nil)
        catalogControllerShortcuts.setEnabled(shellFree && catalogTabSelected && !showsConsole)
        controllerInput.setEnabled(shellFree
            && (catalogTabSelected || showsConsole || store.settings.switchToConsoleOnPad))
    }

    private func disableControllerInput() {
        catalogControllerShortcuts.setEnabled(false)
        controllerInput.setEnabled(false)
    }

    private var queueOverlayTransition: AnyTransition {
        return .asymmetric(
            insertion: .opacity,
            removal: .opacity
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

    /// Drawn as `OpenNOWEmptyState` (§2); the type keeps its name for its call sites.
    var body: some View {
        OpenNOWEmptyState(title, systemImage: systemImage) {
            description
        } actions: {
            actions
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
}

extension View {
    @ViewBuilder
    func numericTextTransition(value: Int) -> some View {
        if #available(iOS 17, tvOS 17, *) {
            self
                .contentTransition(.numericText())
                .animation(.spring(response: 0.32, dampingFraction: 0.82), value: value)
        } else {
            self
                .animation(.spring(response: 0.32, dampingFraction: 0.82), value: value)
        }
    }

    @ViewBuilder
    func numericQueueTransition(value: Int) -> some View {
        numericTextTransition(value: value)
    }
}

#Preview {
    ContentView()
        .environmentObject(OpenNOWStore())
}
