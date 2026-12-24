import SwiftUI

/// Library (§6.2): the header counts the games the grid is showing; under it the search row
/// (search field, the filter button that opens `CatalogFilterSheet`, Add Game), the collection
/// chips with their counts, then a poster grid, or a list at accessibility text sizes or when
/// the list layout is chosen.
struct LibraryView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.openNowTheme) private var theme
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @Environment(\.openNowSearchRequest) private var searchRequest
    @Environment(\.openNowTabReselection) private var reselection
    @StateObject private var presentation = LibraryPresentationModel()
    @State private var criteria: LibraryScreenCriteria
    @State private var layout = CatalogLayout.grid
    @State private var showingFilters = false
    @State private var showingAddGame = false
    @State private var pendingLaunchRequest: GameLaunchRequest?
    @State private var selectedGameForDetails: CloudGame?
    @State private var selectedGameForLauncher: CloudGame?
    @FocusState private var searchFocused: Bool

    init(initialCriteria: LibraryScreenCriteria = LibraryScreenCriteria()) {
        _criteria = State(initialValue: initialCriteria)
    }

    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }
    private var effectiveLayout: CatalogLayout { dynamicTypeSize.isAccessibilitySize ? .list : layout }

    var body: some View {
        NavigationStack {
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 12) {
                        Color.clear.frame(height: 0).id(OpenNOWScrollTop.id).padding(.bottom, -12)
                        if store.user == nil {
                            OpenNOWEmptyState("Sign In to See Your Library", systemImage: "person.crop.circle") {
                                EmptyView()
                            } actions: {
                                EmptyView()
                            }
                            .frame(minHeight: 320)
                        } else {
                            if presentation.totalCount > 0, store.catalogError != nil {
                                CatalogFailureNotice()
                            }
                            if searchInHeader {
                                headerModeRow
                            } else {
                                searchRow
                                if presentation.totalCount > 0 {
                                    collectionChips
                                }
                            }
                            libraryContent
                                .padding(.top, 4)
                        }
                    }
                    .padding(.horizontal, gutter)
                    .padding(.top, 8)
                    .padding(.bottom, 24)
                    .frame(maxWidth: 1120)
                    .frame(maxWidth: .infinity)
                }
                .scrollDismissesKeyboard(.interactively)
                .onChangeCompat(of: reselection) { _ in OpenNOWScrollTop.scroll(proxy) }
                .onChangeCompat(of: searchRequest) { _ in focusSearch(proxy) }
            }
            .openNowRootPageHeader("Library", subtitle: store.user == nil ? nil : presentation.headerSubtitle,
                                   compactSubtitle: store.user == nil ? nil : presentation.headerCompactSubtitle) {
                if searchInHeader && store.user != nil {
                    OpenNOWHeaderSearchField(text: $criteria.query, prompt: "Search your library",
                                             focus: $searchFocused)
                }
            }
            .refreshable { await store.refreshCatalog() }
            .background {
                OpenNOWScreenBackground(settings: store.settings, art: store.screenBackgroundArtURL)
            }
            .sheet(isPresented: $showingAddGame) { AddLibraryGameSheet().environmentObject(store) }
            .sheet(isPresented: $showingFilters) {
                CatalogFilterSheet(values: filterValues, options: filterOptions, layout: $layout)
            }
        }
        .onAppear { updatePresentation() }
        .onChangeCompat(of: store.catalogRevision) { _ in updatePresentation() }
        .onChangeCompat(of: store.user?.userId) { _ in updatePresentation() }
        .onChangeCompat(of: store.settings.favoriteGameIds) { _ in updatePresentation() }
        .onChangeCompat(of: criteria) { _ in updatePresentation() }
        .onDisappear { presentation.cancel() }
        .presentGameDetailsSheet(selectedGame: $selectedGameForDetails, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .launcherSelectionModalSheet(selectedGame: $selectedGameForLauncher, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .printedWasteLaunchSheet(pendingLaunchRequest: $pendingLaunchRequest)
    }

    // MARK: Search row and chips

    /// The iPad shell (§4.5) puts the search field in the header bar, as desktop does; the
    /// page keeps the chips, the filter button and Add Game in one row under it.
    private var searchInHeader: Bool {
        horizontalSizeClass == .regular && verticalSizeClass == .regular
    }

    private var headerModeRow: some View {
        HStack(spacing: 8) {
            if presentation.totalCount > 0 {
                collectionChipsScroller(inset: 0)
            } else {
                Spacer(minLength: 0)
            }
            if presentation.isUpdating || store.isLoadingGames {
                ProgressView()
                    .controlSize(.small)
                    .tint(theme.textMuted)
                    .accessibilityLabel("Updating library")
            }
            OpenNOWFieldButton(glyph: .sliders, accessibilityLabel: "Filters", showsDot: criteria.hasFilters) {
                showingFilters = true
            }
            .accessibilityValue(criteria.hasFilters ? "Active" : "")
            OpenNOWFieldButton(glyph: .plus, accessibilityLabel: "Add Game") { showingAddGame = true }
        }
    }

    private var searchRow: some View {
        HStack(spacing: 8) {
            OpenNOWSearchField(text: $criteria.query, prompt: "Search your library",
                               isFilterActive: criteria.hasFilters, focus: $searchFocused) {
                showingFilters = true
            }
            if presentation.isUpdating || store.isLoadingGames {
                ProgressView()
                    .controlSize(.small)
                    .tint(theme.textMuted)
                    .accessibilityLabel("Updating library")
            }
            OpenNOWFieldButton(glyph: .plus, accessibilityLabel: "Add Game") { showingAddGame = true }
        }
    }

    /// "All", "Favourites", then one chip per store in the library (§6.2). Each count is what
    /// the grid would show with that chip chosen, so the chosen chip's count is the header's.
    private var collectionChips: some View {
        // Bleeds to the screen edges, so chips scroll out under the gutter.
        collectionChipsScroller(inset: gutter)
            .padding(.horizontal, -gutter)
    }

    private func collectionChipsScroller(inset: CGFloat) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(collections, id: \.self) { collection in
                    OpenNOWChip(collection.title, count: presentation.counts.count(for: collection),
                                store: collection.storeMark, isSelected: criteria.isShowing(collection)) {
                        criteria = criteria.showing(collection)
                    }
                }
            }
            .padding(.horizontal, inset)
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Collections")
    }

    private var collections: [LibraryCollection] {
        var stores = presentation.stores
        if let selected = criteria.storefront, !stores.contains(selected) { stores.append(selected) }
        return [.all, .favourites] + stores.map(LibraryCollection.store)
    }

    // MARK: Filter sheet

    private var filterValues: Binding<CatalogFilterValues<LibraryOrder>> {
        Binding {
            CatalogFilterValues(sort: criteria.order, store: criteria.storefront, genre: criteria.genre,
                                platform: criteria.platform, touchOnly: criteria.touchOnly)
        } set: { values in
            var updated = criteria
            // A store chosen here is the same choice as its chip, which shows the whole library.
            if values.store != nil, values.store != updated.storefront { updated.favoritesOnly = false }
            updated.order = values.sort
            updated.storefront = values.store
            updated.genre = values.genre
            updated.platform = values.platform
            updated.touchOnly = values.touchOnly
            criteria = updated
        }
    }

    private var filterOptions: CatalogFilterOptions<LibraryOrder> {
        CatalogFilterOptions(
            sorts: LibraryOrder.allCases.map { OpenNOWOption(value: $0, label: $0.title) },
            defaultSort: LibraryScreenCriteria().order,
            stores: presentation.stores.map {
                CatalogFilterChoice(id: $0, title: storeDisplayName($0), store: $0,
                                    count: presentation.counts.stores[$0] ?? 0)
            },
            genres: presentation.genres.map { CatalogFilterChoice(id: $0, title: $0) },
            platforms: presentation.platforms.map { CatalogFilterChoice(id: $0, title: $0) },
            offersTouchFilter: true
        )
    }

    // MARK: Content

    @ViewBuilder
    private var libraryContent: some View {
        if presentation.totalCount == 0 && (store.isLoadingGames || presentation.isUpdating) {
            loadingLibrary
        } else if presentation.totalCount == 0, let error = store.catalogError {
            OpenNOWEmptyState("Couldn’t Load Your Library", systemImage: "wifi.exclamationmark") {
                Text(error)
            } actions: {
                Button(recoveryTitle, action: recoverLibrary)
                    .buttonStyle(.openNowPrimary)
            }
            .frame(minHeight: 300)
        } else if presentation.items.isEmpty {
            emptyLibrary
        } else if effectiveLayout == .grid {
            LazyVGrid(columns: gridColumns, alignment: .leading, spacing: 16) {
                ForEach(presentation.items) { item in
                    CatalogPosterCard(
                        game: item.game,
                        qaSource: "library",
                        onOpenDetails: { selectedGameForDetails = $0 },
                        onPlay: launchFromCard,
                        onChooseLauncher: { selectedGameForLauncher = $0 }
                    )
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Games")
        } else {
            LazyVStack(spacing: 0) {
                ForEach(presentation.items) { item in
                    CatalogGameRow(
                        game: item.game,
                        subtitle: item.entry.subtitle,
                        isFavorite: item.isFavorite,
                        supportsTouch: item.entry.supportsTouch,
                        onDetails: { selectedGameForDetails = item.game },
                        onPlay: { launchFromCard(item.game) },
                        onFavorite: { store.toggleFavorite(item.game) },
                        onChooseLauncher: { selectedGameForLauncher = item.game }
                    )
                    .equatable()
                    OpenNOWRowDivider()
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityLabel("Games")
        }
    }

    /// Three columns on an iPhone in portrait; adaptive columns in landscape (104–132 pt, §4.4)
    /// and on iPad (from 132 pt).
    private var gridColumns: [GridItem] {
        OpenNOWPosterMetrics.gridColumns(horizontal: horizontalSizeClass, vertical: verticalSizeClass,
                                         spacing: OpenNOWSpacing.shelfGap(horizontalSizeClass))
    }

    private var loadingLibrary: some View {
        LazyVGrid(columns: gridColumns, alignment: .leading, spacing: 16) {
            ForEach(0..<9, id: \.self) { _ in
                OpenNOWPosterSkeleton()
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Loading your games")
    }

    private var emptyLibrary: some View {
        OpenNOWEmptyState(emptyTitle, systemImage: emptySymbol) {
            Text(emptyDescription)
        } actions: {
            VStack(spacing: 10) {
                if criteria.isNarrowed {
                    Button(criteria.favoritesOnly && !criteria.hasFilters && criteria.query.isEmpty
                           ? "Show All Games" : "Clear Search and Filters") {
                        criteria.clearNarrowing()
                    }
                    .buttonStyle(.openNowPrimary)
                } else if store.accountConnectors.contains(where: \.isLinked) {
                    Button("Refresh Library") { Task { await store.refreshCatalog() } }
                        .buttonStyle(.openNowPrimary)
                    Button("Add a Game") { showingAddGame = true }
                        .buttonStyle(.openNowSecondary)
                } else {
                    Button("Link a Game Store") { store.pendingSettingsRoute = .account }
                        .buttonStyle(.openNowPrimary)
                    Button("Add a Game") { showingAddGame = true }
                        .buttonStyle(.openNowSecondary)
                }
            }
        }
        .frame(minHeight: 300)
    }

    private var emptyTitle: String {
        if !criteria.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "No Games Found" }
        if criteria.hasFilters { return "No Games Match These Filters" }
        if criteria.favoritesOnly { return "No Favourites Yet" }
        return "Make This Library Yours"
    }

    private var emptySymbol: String {
        if !criteria.query.isEmpty { return "magnifyingglass" }
        if criteria.hasFilters { return "line.3.horizontal.decrease.circle" }
        return criteria.favoritesOnly ? "star" : "gamecontroller"
    }

    private var emptyDescription: String {
        if !criteria.query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return "Try another title, or clear your filters to search all the games in your library."
        }
        if criteria.hasFilters { return "Try a different store or remove a filter to see more of your games." }
        if criteria.favoritesOnly { return "Pin a game to Home from its details or its touch-and-hold menu. It’ll be waiting here." }
        if store.accountConnectors.contains(where: \.isLinked) {
            return "Your linked stores haven’t returned any owned games yet. Refresh your library, or add a game manually."
        }
        return "Link your game stores to bring your owned games together, or add a GeForce NOW game manually."
    }

    private var recoveryTitle: String {
        let failure = store.lastFailure
        return failure?.message == store.catalogError ? failure?.recovery.label ?? "Try Again" : "Try Again"
    }

    private func recoverLibrary() {
        if let failure = store.lastFailure, failure.message == store.catalogError, failure.recovery.label != nil {
            store.performRecovery(failure.recovery)
        } else {
            Task { await store.refreshCatalog() }
        }
    }

    /// The pill's Search (and Home's, which comes here): back to the top, where the field is,
    /// then focus it once the scroll has started.
    private func focusSearch(_ proxy: ScrollViewProxy) {
        guard store.user != nil else { return }
        OpenNOWScrollTop.scroll(proxy)
        DispatchQueue.main.async { searchFocused = true }
    }

    private func updatePresentation() {
        presentation.update(
            games: store.visibleLibraryGames,
            sourceRevision: store.catalogRevision,
            accountID: store.user?.userId,
            favoriteIDs: store.settings.favoriteGameIds,
            criteria: criteria
        )
    }

    private func launchFromCard(_ game: CloudGame) {
        switch store.launchChoice(for: game) {
        case .chooseLauncher: selectedGameForLauncher = game
        case let .launch(option): pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
    }
}

/// A Library chip: the whole library, the pinned set, or one store's games.
enum LibraryCollection: Hashable, Sendable {
    case all
    case favourites
    case store(String)

    var title: String {
        switch self {
        case .all: return "All"
        case .favourites: return "Favourites"
        case let .store(id): return storeDisplayName(id)
        }
    }

    var storeMark: String? {
        if case let .store(id) = self { return id }
        return nil
    }
}

enum LibraryOrder: String, CaseIterable, Identifiable, Hashable, Sendable {
    case recent
    case title
    var id: String { rawValue }
    var title: String { self == .recent ? "Recently Played" : "Title" }
    var symbol: String { self == .recent ? "clock.arrow.circlepath" : "textformat" }
}

struct LibraryScreenCriteria: Equatable, Sendable {
    var query = ""
    var storefront: String?
    var genre: String?
    var platform: String?
    var favoritesOnly = false
    var touchOnly = false
    var order = LibraryOrder.recent

    var hasFilters: Bool { storefront != nil || genre != nil || platform != nil || touchOnly }
    var isNarrowed: Bool { hasFilters || favoritesOnly || !query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    mutating func clearFilters() {
        storefront = nil
        genre = nil
        platform = nil
        touchOnly = false
    }

    mutating func clearNarrowing() {
        clearFilters()
        query = ""
        favoritesOnly = false
    }

    /// These criteria with a chip chosen. Chips are one choice: All clears the favourites and
    /// store narrowing, Favourites shows the pinned set from every store, a store shows all of
    /// that store's games. Search, genre, platform and touch filters are kept.
    func showing(_ collection: LibraryCollection) -> LibraryScreenCriteria {
        var criteria = self
        switch collection {
        case .all:
            criteria.favoritesOnly = false
            criteria.storefront = nil
        case .favourites:
            criteria.favoritesOnly = true
            criteria.storefront = nil
        case let .store(id):
            criteria.favoritesOnly = false
            criteria.storefront = id
        }
        return criteria
    }

    func isShowing(_ collection: LibraryCollection) -> Bool { showing(collection) == self }
}

/// What each Library chip would show under the current search and filters.
struct LibraryCollectionCounts: Equatable, Sendable {
    var all = 0
    var favourites = 0
    var stores: [String: Int] = [:]

    func count(for collection: LibraryCollection) -> Int {
        switch collection {
        case .all: return all
        case .favourites: return favourites
        case let .store(id): return stores[id] ?? 0
        }
    }
}

struct LibraryCatalogEntry: Equatable, Sendable {
    let game: CloudGame
    let storefronts: [String]
    let subtitle: String
    let searchableText: String
    let supportsTouch: Bool
    let lastPlayed: Date
}

struct LibraryGameItem: Identifiable, Equatable, Sendable {
    let entry: LibraryCatalogEntry
    let isFavorite: Bool
    var id: String { entry.game.id }
    var game: CloudGame { entry.game }
}

struct LibraryCatalogIndex: Sendable {
    let entries: [LibraryCatalogEntry]
    let stores: [String]
    let genres: [String]
    let platforms: [String]

    init(games: [CloudGame]) throws {
        var entries: [LibraryCatalogEntry] = []
        var stores = Set<String>()
        var genres = Set<String>()
        var platforms = Set<String>()
        entries.reserveCapacity(games.count)
        for game in games {
            try Task.checkCancellation()
            let ownedStores = game.ownedStorefronts
            let storefronts = (ownedStores.isEmpty ? gameResolvedStores(game: game) : ownedStores)
                .map { $0.trimmingCharacters(in: .whitespacesAndNewlines).uppercased() }
                .filter { !$0.isEmpty && $0 != "AUTO" }
            stores.formUnion(storefronts)
            if !game.genre.isEmpty && game.genre != "Cloud Game" { genres.insert(game.genre) }
            if !game.platform.isEmpty { platforms.insert(game.platform) }
            let searchableText = ([game.title, game.genre, game.platform, game.summary, game.longDescription, game.publisher, game.developer]
                .compactMap { $0 } + (game.featureLabels ?? []) + (game.tags ?? []) + (game.stores ?? [])
                + game.launchOptions.map(\.storefront)).joined(separator: " ")
            entries.append(LibraryCatalogEntry(
                game: game, storefronts: storefronts,
                subtitle: storefronts.map(storeDisplayName).joined(separator: " · "),
                searchableText: searchableText,
                supportsTouch: NativeTouchSupport.catalogClaimsTouchSupport(game),
                lastPlayed: game.lastPlayedInstant ?? .distantPast
            ))
        }
        self.entries = entries
        self.stores = stores.sorted()
        self.genres = genres.sorted()
        self.platforms = platforms.sorted()
    }

    func items(matching criteria: LibraryScreenCriteria, favoriteIDs: Set<String>) throws -> [LibraryGameItem] {
        let terms = Self.searchTerms(criteria)
        var matches: [LibraryGameItem] = []
        for entry in entries {
            try Task.checkCancellation()
            let favorite = favoriteIDs.contains(entry.game.id)
            guard Self.entry(entry, favorite: favorite, matches: criteria, terms: terms) else { continue }
            matches.append(LibraryGameItem(entry: entry, isFavorite: favorite))
        }
        var comparisons = 0
        return try matches.sorted {
            comparisons += 1
            if comparisons.isMultiple(of: 256) { try Task.checkCancellation() }
            if criteria.order == .recent, $0.entry.lastPlayed != $1.entry.lastPlayed {
                return $0.entry.lastPlayed > $1.entry.lastPlayed
            }
            return $0.game.title.localizedCaseInsensitiveCompare($1.game.title) == .orderedAscending
        }
    }

    /// Each chip's count, from the same test `items(matching:)` uses with that chip chosen.
    func collectionCounts(matching criteria: LibraryScreenCriteria, favoriteIDs: Set<String>) throws
        -> LibraryCollectionCounts {
        let base = criteria.showing(.all)
        let terms = Self.searchTerms(base)
        var counts = LibraryCollectionCounts()
        for entry in entries {
            try Task.checkCancellation()
            let favorite = favoriteIDs.contains(entry.game.id)
            guard Self.entry(entry, favorite: favorite, matches: base, terms: terms) else { continue }
            counts.all += 1
            if favorite { counts.favourites += 1 }
            for store in Set(entry.storefronts) { counts.stores[store, default: 0] += 1 }
        }
        return counts
    }

    private static func searchTerms(_ criteria: LibraryScreenCriteria) -> [String] {
        criteria.query.split(whereSeparator: \.isWhitespace).map(String.init)
    }

    private static func entry(_ entry: LibraryCatalogEntry, favorite: Bool, matches criteria: LibraryScreenCriteria,
                              terms: [String]) -> Bool {
        (!criteria.favoritesOnly || favorite)
            && (!criteria.touchOnly || entry.supportsTouch)
            && (criteria.storefront.map { entry.storefronts.contains($0) } ?? true)
            && (criteria.genre.map { entry.game.genre == $0 } ?? true)
            && (criteria.platform.map { entry.game.platform == $0 } ?? true)
            && terms.allSatisfy { entry.searchableText.localizedCaseInsensitiveContains($0) }
    }
}

/// Library's games for some criteria, worked out off the main thread: the touch Library and the
/// console Library (`ConsoleLibraryModel`) each own one.
@MainActor
final class LibraryPresentationModel: ObservableObject {
    @Published private(set) var items: [LibraryGameItem] = []
    @Published private(set) var totalCount = 0
    @Published private(set) var stores: [String] = []
    @Published private(set) var genres: [String] = []
    @Published private(set) var platforms: [String] = []
    @Published private(set) var counts = LibraryCollectionCounts()
    /// Whether `items` came from criteria that narrow the library.
    @Published private(set) var isNarrowed = false
    @Published private(set) var isUpdating = true

    private struct Key: Equatable {
        let sourceRevision: UUID
        let accountID: String?
        let favoriteIDs: [String]
        let criteria: LibraryScreenCriteria
    }

    private struct Calculation: Sendable {
        let index: LibraryCatalogIndex
        let items: [LibraryGameItem]
        let counts: LibraryCollectionCounts
    }

    private var key: Key?
    private var indexedRevision: UUID?
    private var indexedAccountID: String?
    private var index: LibraryCatalogIndex?
    private var generation = UUID()
    private var computation: Task<Calculation, Error>?

    /// The header subtitle, counted from the same `items` the grid shows (§4.4): "N games", or
    /// "N of M games" while a search, chip or filter narrows the library. Nil until the first count.
    var headerSubtitle: String? {
        if isUpdating && totalCount == 0 { return nil }
        if isNarrowed { return "\(items.count) of \(totalCount) \(totalCount == 1 ? "game" : "games")" }
        return items.count == 1 ? "1 game" : "\(items.count) games"
    }

    /// The same count for a header with a session chip beside the profile chip: "N/M" or "N".
    var headerCompactSubtitle: String? {
        if isUpdating && totalCount == 0 { return nil }
        return isNarrowed ? "\(items.count)/\(totalCount)" : "\(items.count)"
    }

    func update(games: [CloudGame], sourceRevision: UUID, accountID: String?, favoriteIDs: [String], criteria: LibraryScreenCriteria) {
        let requested = Key(sourceRevision: sourceRevision, accountID: accountID, favoriteIDs: favoriteIDs, criteria: criteria)
        guard key != requested else { return }
        let accountChanged = (key?.accountID ?? indexedAccountID) != accountID
        computation?.cancel()
        key = requested
        generation = UUID()
        let requestedGeneration = generation
        if accountChanged {
            index = nil
            indexedRevision = nil
            indexedAccountID = accountID
            items = []
            totalCount = 0
            stores = []
            genres = []
            platforms = []
            counts = LibraryCollectionCounts()
            isNarrowed = false
        }
        isUpdating = true
        let reusableIndex = indexedRevision == sourceRevision && indexedAccountID == accountID ? index : nil
        let computation = Task.detached(priority: .userInitiated) {
            let index = try reusableIndex ?? LibraryCatalogIndex(games: games)
            let favorites = Set(favoriteIDs)
            let items = try index.items(matching: criteria, favoriteIDs: favorites)
            let counts = try index.collectionCounts(matching: criteria, favoriteIDs: favorites)
            try Task.checkCancellation()
            return Calculation(index: index, items: items, counts: counts)
        }
        self.computation = computation
        Task { [weak self] in
            do {
                let result = try await computation.value
                guard let self, self.generation == requestedGeneration else { return }
                self.index = result.index
                self.indexedRevision = sourceRevision
                self.indexedAccountID = accountID
                self.items = result.items
                self.counts = result.counts
                self.isNarrowed = criteria.isNarrowed
                self.totalCount = result.index.entries.count
                self.stores = result.index.stores
                self.genres = result.index.genres
                self.platforms = result.index.platforms
                self.isUpdating = false
            } catch {
                guard let self, self.generation == requestedGeneration else { return }
                self.isUpdating = false
            }
        }
    }

    func cancel() {
        computation?.cancel()
        computation = nil
        generation = UUID()
        key = nil
        isUpdating = false
    }

    deinit { computation?.cancel() }
}

/// A game in the Library or Store list layout, used at accessibility text sizes or when List is
/// chosen: 60 × 80 art, the title in `rowTitle` and its stores in `caption` `textMuted`, at
/// least `rowMinHeight` tall. Like the poster, a tap opens details and the long-press menu holds
/// Play, Pin to Home / Remove from Home and Choose Launcher.
struct CatalogGameRow: View, Equatable {
    @EnvironmentObject private var shortcuts: CatalogControllerShortcutCoordinator
    @Environment(\.gameDetailsTransition) private var transition
    @Environment(\.openNowTheme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @FocusState private var focused: Bool
    @State private var legacyFocused = false
    @State private var sourceID = UUID()
    @State private var shortcutOwner = UUID()
    let game: CloudGame
    let subtitle: String
    let isFavorite: Bool
    let supportsTouch: Bool
    let onDetails: () -> Void
    let onPlay: () -> Void
    let onFavorite: () -> Void
    let onChooseLauncher: () -> Void

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.game == rhs.game && lhs.subtitle == rhs.subtitle && lhs.isFavorite == rhs.isFavorite
            && lhs.supportsTouch == rhs.supportsTouch
    }

    private var isFocused: Bool { focused || legacyFocused }
    private var canPlay: Bool { OpenNOWPlatform.supportsEmbeddedStreamer && !game.launchOptions.isEmpty }

    var body: some View {
        Button(action: openDetails) {
            HStack(spacing: 14) {
                artwork
                VStack(alignment: .leading, spacing: 4) {
                    Text(game.title)
                        .font(.openNow.rowTitle)
                        .foregroundStyle(theme.label)
                        .multilineTextAlignment(.leading)
                        .fixedSize(horizontal: false, vertical: true)
                    if !subtitle.isEmpty {
                        Text(subtitle)
                            .font(.openNow.caption)
                            .foregroundStyle(theme.textMuted)
                            .multilineTextAlignment(.leading)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                if isFavorite {
                    OpenNOWIcon(.star, size: 14, relativeTo: .caption)
                        .foregroundStyle(theme.textMuted)
                }
                Image(systemName: "chevron.right")
                    .font(.system(size: 13, weight: .semibold))
                    .foregroundStyle(theme.textMuted)
                    .accessibilityHidden(true)
            }
            .padding(.vertical, 10)
            .frame(minHeight: OpenNOWSpacing.rowMinHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .controllerFocusableCompat(fallbackActivation: openDetails, onLegacyFocusChange: { legacyFocused = $0 })
        .focused($focused)
        .accessibilityLabel(game.title)
        .accessibilityValue([subtitle, isFavorite ? "pinned" : nil,
                             supportsTouch ? "Touch controls" : nil].compactMap { $0 }.joined(separator: ", "))
        .accessibilityHint("Opens game details")
        .contextMenu {
            if canPlay {
                Button(action: onPlay) { Label("Play", systemImage: "play.fill") }
            }
            Button(action: onFavorite) {
                Label(isFavorite ? "Remove from Home" : "Pin to Home",
                      systemImage: isFavorite ? "star.slash" : "star")
            }
            if canPlay, game.launchOptions.count > 1 {
                Button(action: onChooseLauncher) { Label("Choose Launcher", systemImage: "rectangle.stack") }
            }
        }
        .onChangeCompat(of: isFocused) { registerShortcuts($0) }
        .onChangeCompat(of: shortcuts.isEnabled) { registerShortcuts($0 && isFocused) }
        .onDisappear { shortcuts.clearFocusedActions(owner: shortcutOwner) }
    }

    private var artwork: some View {
        let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous)
        return GameArtworkView(game: game, iconSize: 20)
            .frame(width: 60, height: 80)
            .clipShape(shape)
            .gameDetailsArtworkSource(id: sourceID, cornerRadius: OpenNOWRadius.control)
            .overlay {
                shape.strokeBorder(isFocused ? theme.focus : theme.seam, lineWidth: isFocused ? 2 : 1)
            }
            .animation(OpenNOWMotionToken.focus.animation(reduceMotion: reduceMotion), value: isFocused)
    }

    private func openDetails() {
        Haptics.light()
        transition?.selectSource(GameDetailsTransitionOrigin(sourceID: sourceID, gameKey: catalogStableGameKey(game)))
        onDetails()
    }

    private func registerShortcuts(_ enabled: Bool) {
        shortcuts.updateFocusedActions(owner: shortcutOwner, isFocused: enabled, togglePin: onFavorite)
    }
}

/// Add a game by name, GeForce NOW link or app ID, and remove ones added before. Drawn on
/// `shell` with `panel` rows and the redesign type, like the restyled Settings pages.
private struct AddLibraryGameSheet: View {
    @EnvironmentObject private var store: OpenNOWStore
    @Environment(\.dismiss) private var dismiss
    @Environment(\.openNowTheme) private var theme
    @State private var input = ""
    @State private var title = ""
    @State private var storefront = "STEAM"
    @State private var results: [CloudGame] = []
    @State private var isLookingUp = false
    @State private var lookupTask: Task<Void, Never>?
    @State private var error: String?
    @State private var gameToRemove: CloudGame?

    private var canFind: Bool { !input.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && !isLookingUp }

    var body: some View {
        NavigationStack {
            Form {
                Section {
                    TextField("Game name, GeForce NOW link, or app ID", text: $input)
                        .textInputAutocapitalization(.never)
                        .autocorrectionDisabled()
                    TextField("Name for a manually added app ID (optional)", text: $title)
                    Picker("Store for a manually added app ID", selection: $storefront) {
                        Text("Steam").tag("STEAM")
                        Text("Epic").tag("EPIC")
                        Text("GOG").tag("GOG")
                        Text("Xbox").tag("XBOX")
                        Text("Ubisoft").tag("UPLAY")
                    }
                    Button {
                        lookupTask = Task { await findGames() }
                    } label: {
                        HStack {
                            Text("Find Game")
                                .font(.openNow.button)
                                .foregroundStyle(canFind ? theme.focus : theme.textMuted)
                            if isLookingUp { Spacer(); ProgressView() }
                        }
                    }
                    .disabled(!canFind)
                } header: {
                    OpenNOWSectionHeader("Find a Game")
                } footer: {
                    Text("Added games stay in this account’s Library. A GeForce NOW app ID is different from a Steam store ID. NVIDIA still controls game availability.")
                        .font(.openNow.caption)
                        .foregroundStyle(theme.textMuted)
                }
                .listRowBackground(theme.panel)
                if let error {
                    Section {
                        Text(error)
                            .font(.openNow.body)
                            .foregroundStyle(theme.dangerText)
                    }
                    .listRowBackground(theme.panel)
                }
                if !results.isEmpty {
                    Section {
                        ForEach(results) { game in
                            Button {
                                store.addImportedGame(game)
                                dismiss()
                            } label: {
                                HStack(spacing: 12) {
                                    VStack(alignment: .leading, spacing: 2) {
                                        Text(game.title)
                                            .font(.openNow.rowTitle)
                                            .foregroundStyle(theme.label)
                                        Text(game.platform)
                                            .font(.openNow.caption)
                                            .foregroundStyle(theme.textMuted)
                                    }
                                    Spacer()
                                    OpenNOWIcon(.plus, size: 18)
                                        .foregroundStyle(theme.focus)
                                }
                                .frame(minHeight: OpenNOWSpacing.hitTarget)
                                .contentShape(Rectangle())
                            }
                            .accessibilityLabel("Add \(game.title)")
                        }
                    } header: {
                        OpenNOWSectionHeader("Results")
                    }
                    .listRowBackground(theme.panel)
                }
                if !store.importedGames.isEmpty {
                    Section {
                        ForEach(store.importedGames) { game in
                            HStack {
                                Text(game.title)
                                    .font(.openNow.rowTitle)
                                    .foregroundStyle(theme.label)
                                Spacer()
                                Button(role: .destructive) { gameToRemove = game } label: {
                                    Image(systemName: "minus.circle")
                                        .font(.system(size: 18, weight: .medium))
                                        .foregroundStyle(theme.dangerText)
                                        .minimumHitTarget()
                                }
                                .buttonStyle(.borderless)
                                .accessibilityLabel("Remove \(game.title) from added games")
                            }
                        }
                    } header: {
                        OpenNOWSectionHeader("Added Games")
                    }
                    .listRowBackground(theme.panel)
                }
            }
            .font(.openNow.body)
            .foregroundStyle(theme.label)
            .scrollContentBackground(.hidden)
            .listRowSeparatorTint(theme.seamSoft)
            .background(theme.shell.ignoresSafeArea())
            .navigationTitle("Add Game")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Done") { dismiss() }
                        .font(.openNow.button)
                }
            }
            .onChangeCompat(of: input) { _ in cancelLookup() }
            .onChangeCompat(of: title) { _ in cancelLookup() }
            .onChangeCompat(of: storefront) { _ in cancelLookup() }
            .onDisappear(perform: cancelLookup)
            .confirmationDialog(
                "Remove Added Game?",
                isPresented: Binding(
                    get: { gameToRemove != nil },
                    set: { if !$0 { gameToRemove = nil } }
                ),
                titleVisibility: .visible,
                presenting: gameToRemove
            ) { game in
                Button("Remove from Added Games", role: .destructive) {
                    store.removeImportedGame(game)
                    gameToRemove = nil
                }
                Button("Cancel", role: .cancel) { gameToRemove = nil }
            } message: { game in
                Text("Remove \(game.title) from this account’s added games? This won’t change ownership in your game stores or end a cloud session.")
            }
        }
        .presentationBackground(theme.shell)
    }

    /// A search for what the fields no longer say must not fill in results or an error.
    private func cancelLookup() {
        lookupTask?.cancel()
        lookupTask = nil
        isLookingUp = false
        results = []
        error = nil
    }

    @MainActor private func findGames() async {
        isLookingUp = true
        error = nil
        let submittedInput = input
        defer { if !Task.isCancelled { isLookingUp = false } }
        do {
            let matches = try await store.lookupGamesToAdd(submittedInput, title: title, storefront: storefront)
            guard !Task.isCancelled, input == submittedInput else { return }
            results = matches
            if matches.isEmpty { error = "No matching games were returned. Try the GeForce NOW link or app ID." }
        } catch {
            guard !Task.isCancelled, input == submittedInput else { return }
            self.error = error.localizedDescription
        }
    }
}
