import SwiftUI

/// Store (§6.3): the whole catalog. The header counts the games the grid is showing; under it
/// the search row (the field and the filter button that opens `CatalogFilterSheet`, the same
/// sheet Library uses), the All, Favourites and store chips with their counts, then the poster
/// grid in `CatalogSortMode` order. The catalog keeps loading page by page underneath, with a
/// spinner in the search row until it is complete. Search is `store.searchText`, which only this
/// page uses, so it is independent of Library's.
struct BrowseView: View {
    @Environment(\.openNowTheme) private var theme
    @Environment(\.openNowSearchRequest) private var searchRequest
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.verticalSizeClass) private var verticalSizeClass
    @EnvironmentObject private var store: OpenNOWStore
    @State private var criteria: StoreScreenCriteria
    @State private var layout = CatalogLayout.grid
    @State private var showingFilters = false
    @State private var pendingLaunchRequest: GameLaunchRequest?
    @State private var selectedGameForDetails: CloudGame?
    @State private var selectedGameForLauncher: CloudGame?
    @FocusState private var searchFocused: Bool

    init(initialCriteria: StoreScreenCriteria = StoreScreenCriteria()) {
        _criteria = State(initialValue: initialCriteria)
    }

    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }

    var body: some View {
        let selection = StoreCatalogSelection(games: store.filteredCatalogGames, criteria: criteria,
                                              favoriteIDs: Set(store.settings.favoriteGameIds))
        NavigationStack {
            GameCatalogGridView(
                games: selection.games,
                isLoading: store.isLoadingGames && store.allGames.isEmpty,
                isSearching: store.isSearchingCatalog,
                layout: layout,
                emptyTitle: emptyTitle,
                emptySystemImage: isNarrowed ? "line.3.horizontal.decrease.circle" : "square.grid.2x2",
                emptyDescription: isNarrowed ? "Try another search or remove a filter." : nil,
                onOpenDetails: { selectedGameForDetails = $0 },
                onPlay: launchFromCard,
                onChooseLauncher: { selectedGameForLauncher = $0 }
            ) {
                storeHeader(selection)
            } emptyActions: {
                if isNarrowed {
                    Button("Clear Search and Filters", action: clearFilters)
                        .buttonStyle(.openNowPrimary)
                } else if store.catalogError != nil {
                    Button("Try Again") { Task { await store.refreshCatalog() } }
                        .buttonStyle(.openNowPrimary)
                        .disabled(store.isLoadingGames || store.isLoadingFullCatalog)
                }
            }
            .openNowRootPageHeader("Store", subtitle: headerSubtitle(selection),
                                   compactSubtitle: headerCompactSubtitle(selection)) {
                if searchInHeader {
                    OpenNOWHeaderSearchField(text: $store.searchText, prompt: "Search games", focus: $searchFocused)
                }
            }
            .refreshable { await store.refreshCatalog() }
            .background {
                OpenNOWScreenBackground(settings: store.settings, art: store.screenBackgroundArtURL)
            }
            .sheet(isPresented: $showingFilters) {
                CatalogFilterSheet(values: filterValues, options: filterOptions(selection), layout: $layout)
            }
        }
        .onChangeCompat(of: searchRequest) { _ in
            // After the grid has started scrolling back to the search row.
            DispatchQueue.main.async { searchFocused = true }
        }
        .presentGameDetailsSheet(selectedGame: $selectedGameForDetails, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .launcherSelectionModalSheet(selectedGame: $selectedGameForLauncher, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .printedWasteLaunchSheet(pendingLaunchRequest: $pendingLaunchRequest)
    }

    // MARK: Header

    /// "N games" for the whole catalog, "N of M games" while a search, chip or filter narrows it
    /// (§4.4). Nil until the catalog has games.
    private func headerSubtitle(_ selection: StoreCatalogSelection) -> String? {
        let total = store.catalogGames.count
        guard total > 0 else { return nil }
        if isNarrowed { return "\(selection.games.count) of \(total) \(total == 1 ? "game" : "games")" }
        return total == 1 ? "1 game" : "\(total) games"
    }

    /// The same count beside a session chip on a narrow phone: "N/M", or "N".
    private func headerCompactSubtitle(_ selection: StoreCatalogSelection) -> String? {
        let total = store.catalogGames.count
        guard total > 0 else { return nil }
        return isNarrowed ? "\(selection.games.count)/\(total)" : "\(total)"
    }

    @ViewBuilder
    private func storeHeader(_ selection: StoreCatalogSelection) -> some View {
        CatalogFailureNotice()
        if searchInHeader {
            headerModeRow(selection)
        } else {
            searchRow
            if !store.catalogGames.isEmpty {
                collectionChips(selection)
            }
        }
    }

    /// The iPad shell (§4.5) puts the search field in the header bar, as desktop does; the
    /// page keeps the chips and the filter button in one row under it.
    private var searchInHeader: Bool {
        horizontalSizeClass == .regular && verticalSizeClass == .regular
    }

    private func headerModeRow(_ selection: StoreCatalogSelection) -> some View {
        HStack(spacing: 8) {
            if !store.catalogGames.isEmpty {
                collectionChipsScroller(selection, inset: 0)
            } else {
                Spacer(minLength: 0)
            }
            if store.isLoadingFullCatalog || store.isSearchingCatalog {
                ProgressView()
                    .controlSize(.small)
                    .tint(theme.textMuted)
                    .frame(minWidth: 20)
                    .accessibilityLabel(store.isSearchingCatalog ? "Searching games" : "Loading full catalog")
            }
            OpenNOWFieldButton(glyph: .sliders, accessibilityLabel: "Filters", showsDot: criteria.hasFilters) {
                showingFilters = true
            }
            .accessibilityValue(criteria.hasFilters ? "Active" : "")
        }
    }

    private var searchRow: some View {
        HStack(spacing: 8) {
            OpenNOWSearchField(text: $store.searchText, prompt: "Search games",
                               isFilterActive: criteria.hasFilters, focus: $searchFocused) {
                showingFilters = true
            }
            if store.isLoadingFullCatalog || store.isSearchingCatalog {
                ProgressView()
                    .controlSize(.small)
                    .tint(theme.textMuted)
                    .frame(minWidth: 20)
                    .accessibilityLabel(store.isSearchingCatalog ? "Searching games" : "Loading full catalog")
            }
        }
    }

    /// "All", "Favourites", then one chip per store in the catalog. Each count is what the grid
    /// would show with that chip chosen, so the chosen chip's count is the header's.
    private func collectionChips(_ selection: StoreCatalogSelection) -> some View {
        // Bleeds to the screen edges, so chips scroll out under the gutter.
        collectionChipsScroller(selection, inset: gutter)
            .padding(.horizontal, -gutter)
    }

    private func collectionChipsScroller(_ selection: StoreCatalogSelection, inset: CGFloat) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(collections, id: \.self) { collection in
                    OpenNOWChip(collection.title, count: selection.counts.count(for: collection),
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
        var stores = store.catalogPresentation.storeFilters
        if let selected = criteria.storefront, !stores.contains(selected) { stores.append(selected) }
        return [.all, .favourites] + stores.map(LibraryCollection.store)
    }

    // MARK: Filter sheet

    private var filterValues: Binding<CatalogFilterValues<CatalogSortMode>> {
        Binding {
            CatalogFilterValues(sort: criteria.sort, store: criteria.storefront, genre: criteria.genre,
                                platform: criteria.platform, touchOnly: criteria.touchOnly)
        } set: { values in
            var updated = criteria
            // A store chosen here is the same choice as its chip, which shows the whole catalog.
            if values.store != nil, values.store != updated.storefront { updated.favoritesOnly = false }
            updated.sort = values.sort
            updated.storefront = values.store
            updated.genre = values.genre
            updated.platform = values.platform
            updated.touchOnly = values.touchOnly
            criteria = updated
        }
    }

    private func filterOptions(_ selection: StoreCatalogSelection) -> CatalogFilterOptions<CatalogSortMode> {
        let games = store.catalogGames
        return CatalogFilterOptions(
            sorts: CatalogSortMode.allCases.map { OpenNOWOption(value: $0, label: $0.title) },
            defaultSort: StoreScreenCriteria().sort,
            stores: store.catalogPresentation.storeFilters.map {
                CatalogFilterChoice(id: $0, title: storeDisplayName($0), store: $0,
                                    count: selection.counts.stores[$0] ?? 0)
            },
            genres: Set(games.map(\.genre).filter { !$0.isEmpty }).sorted()
                .map { CatalogFilterChoice(id: $0, title: $0) },
            platforms: Set(games.map(\.platform).filter { !$0.isEmpty }).sorted()
                .map { CatalogFilterChoice(id: $0, title: $0) },
            offersTouchFilter: true
        )
    }

    // MARK: State

    private var isNarrowed: Bool {
        criteria.isNarrowed || !store.searchText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    private var emptyTitle: String {
        if isNarrowed { return "No Matches" }
        return store.catalogError != nil ? "Games Unavailable" : "No Games"
    }

    private func clearFilters() {
        store.searchText = ""
        criteria = StoreScreenCriteria()
    }

    private func launchFromCard(_ game: CloudGame) {
        switch store.launchChoice(for: game) {
        case .chooseLauncher:
            selectedGameForLauncher = game
        case let .launch(option):
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
    }
}

/// What the Store's chips and filter sheet are set to. The search text is `store.searchText`.
struct StoreScreenCriteria: Equatable {
    var storefront: String?
    var genre: String?
    var platform: String?
    var favoritesOnly = false
    var touchOnly = false
    var sort = CatalogSortMode.title

    var hasFilters: Bool { storefront != nil || genre != nil || platform != nil || touchOnly }
    var isNarrowed: Bool { hasFilters || favoritesOnly }

    /// These criteria with a chip chosen, as Library's chips work: All clears the favourites and
    /// store narrowing, Favourites shows the pinned set from every store, a store shows all of
    /// that store's games. Genre, platform, touch and sort are kept.
    func showing(_ collection: LibraryCollection) -> StoreScreenCriteria {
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

/// The Store's games for some criteria, in their sort order, and each chip's count: what the grid
/// would show with that chip chosen, from the same matching in one pass.
struct StoreCatalogSelection {
    let games: [CloudGame]
    let counts: LibraryCollectionCounts

    init(games source: [CloudGame], criteria: StoreScreenCriteria, favoriteIDs: Set<String>) {
        var counts = LibraryCollectionCounts()
        var shown: [CloudGame] = []
        for game in source {
            guard (criteria.genre.map { game.genre == $0 } ?? true),
                  (criteria.platform.map { game.platform == $0 } ?? true),
                  !criteria.touchOnly || NativeTouchSupport.catalogClaimsTouchSupport(game) else { continue }
            let favorite = favoriteIDs.contains(game.id)
            let stores = Self.storefronts(of: game)
            counts.all += 1
            if favorite { counts.favourites += 1 }
            for store in stores { counts.stores[store, default: 0] += 1 }
            if (!criteria.favoritesOnly || favorite), criteria.storefront.map(stores.contains) ?? true {
                shown.append(game)
            }
        }
        self.counts = counts
        games = criteria.sort.sorted(shown)
    }

    /// The stores a game launches from, as `CatalogPresentation.storeFilters` names them.
    static func storefronts(of game: CloudGame) -> Set<String> {
        Set(game.launchOptions.map { $0.storefront.uppercased() }.filter { !$0.isEmpty && $0 != "AUTO" })
    }
}

enum CatalogSortMode: String, CaseIterable, Identifiable {
    case title
    case lastPlayed
    case genre
    case platform

    var id: String { rawValue }

    var title: String {
        switch self {
        case .title: return "Title"
        case .lastPlayed: return "Recently Played"
        case .genre: return "Genre"
        case .platform: return "Platform"
        }
    }

    var icon: String {
        switch self {
        case .title: return "textformat"
        case .lastPlayed: return "clock.arrow.circlepath"
        case .genre: return "square.grid.2x2"
        case .platform: return "gamecontroller"
        }
    }

    func sorted(_ games: [CloudGame]) -> [CloudGame] {
        switch self {
        case .title:
            return games.sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .lastPlayed:
            let datedGames: [(game: CloudGame, date: Date)] = games.map { game in
                (game: game, date: game.lastPlayedInstant ?? Date.distantPast)
            }
            let sortedGames = datedGames.sorted { left, right in
                if left.date != right.date { return left.date > right.date }
                return left.game.title.localizedCaseInsensitiveCompare(right.game.title) == .orderedAscending
            }
            return sortedGames.map { $0.game }
        case .genre:
            return games.sorted {
                $0.genre == $1.genre
                    ? $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending
                    : $0.genre.localizedCaseInsensitiveCompare($1.genre) == .orderedAscending
            }
        case .platform:
            return games.sorted {
                $0.platform == $1.platform
                    ? $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending
                    : $0.platform.localizedCaseInsensitiveCompare($1.platform) == .orderedAscending
            }
        }
    }
}
