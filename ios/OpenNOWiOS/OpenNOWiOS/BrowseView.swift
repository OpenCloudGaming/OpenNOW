import SwiftUI

struct BrowseView: View {
    @EnvironmentObject private var store: OpenNOWStore
    @State private var criteria = BrowseCatalogCriteria()
    @State private var snapshot: BrowseCatalogSnapshot?
    @State private var pendingLaunchRequest: GameLaunchRequest?
    @State private var selectedGameForDetails: CloudGame?
    @State private var selectedGameForLauncher: CloudGame?

    var body: some View {
        let request = catalogRequest
        let accountSnapshot = snapshot?.request.accountGeneration == request.accountGeneration ? snapshot : nil
        let result = accountSnapshot?.request.canDisplayResults(for: request) == true ? accountSnapshot : nil
        let isUpdating = snapshot?.request != request

        NavigationStack {
            GameCatalogGridView(
                games: result?.games ?? [],
                isLoading: store.isLoadingGames && store.allGames.isEmpty,
                isSearching: isUpdating || store.isSearchingCatalog,
                emptyTitle: store.catalogError != nil && !hasNarrowingFilters ? "Games Unavailable" : hasNarrowingFilters ? "No Matches" : "No Games",
                emptySystemImage: hasNarrowingFilters ? "line.3.horizontal.decrease.circle" : "square.grid.2x2",
                emptyDescription: hasNarrowingFilters ? "Try another search or remove a filter." : nil,
                subtitle: { gameCatalogSubtitle(for: $0) },
                badgeSystemImage: { _ in nil },
                onOpenDetails: { selectedGameForDetails = $0 },
                onPlay: launchFromCard,
                onChooseLauncher: { selectedGameForLauncher = $0 }
            ) {
                browseHeader(result: result, isUpdating: isUpdating)
            } emptyActions: {
                if criteria.hasFilters {
                    Button("Clear Filters") {
                        clearFilters()
                    }
                    .buttonStyle(.borderedProminent)
                    .tint(brandAccent)
                }
            }
            .navigationTitle("Browse")
            .toolbar {
                ToolbarItemGroup(placement: .primaryAction) {
                    filterMenu(index: accountSnapshot?.index)
                    sortMenu
                }
            }
            .searchable(text: $store.searchText, placement: .navigationBarDrawer(displayMode: .automatic), prompt: "Search games")
            .refreshable { await store.refreshCatalog() }
            .background {
                CatalogWallpaperBackdrop(
                    isEnabled: store.settings.catalogWallpaperEnabled,
                    managedFilename: store.settings.catalogWallpaperFilename,
                    preset: store.settings.catalogWallpaperPreset
                )
            }
        }
        .task(id: request) { await updateCatalog(request) }
        .presentGameDetailsSheet(selectedGame: $selectedGameForDetails, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .launcherSelectionModalSheet(selectedGame: $selectedGameForLauncher, store: store) { game, option in
            pendingLaunchRequest = GameLaunchRequest(game: game, launchOption: option)
        }
        .printedWasteLaunchSheet(pendingLaunchRequest: $pendingLaunchRequest)
    }

    private func browseHeader(result: BrowseCatalogSnapshot?, isUpdating: Bool) -> some View {
        VStack(alignment: .leading, spacing: OpenNOWSpacing.md) {
            CatalogFailureNotice()
            CatalogControlsHeader(
                title: result?.countTitle ?? "Games",
                subtitle: store.isLoadingFullCatalog ? "Loading full NVIDIA catalog…" : searchQuery.isEmpty ? "Store catalog" : "Search results",
                chips: activeFilterChips
            ) {
                if store.isLoadingFullCatalog || store.isSearchingCatalog || (isUpdating && result != nil) {
                    ProgressView()
                        .accessibilityLabel(store.isLoadingFullCatalog ? "Loading full catalog" : "Updating games")
                }
            }
        }
    }

    private func filterMenu(index: BrowseCatalogIndex?) -> some View {
        Menu {
            Toggle("Favorites", isOn: $criteria.favoritesOnly)
            Toggle("Touch Controls", isOn: $criteria.touchControlsOnly)

            Picker("Platform", selection: binding(for: $criteria.platform)) {
                Text("Any Platform").tag("")
                ForEach(filterValues(index?.platforms, selected: criteria.platform), id: \.self) { platform in
                    Text(platform).tag(platform)
                }
            }

            Picker("Genre", selection: binding(for: $criteria.genre)) {
                Text("Any Genre").tag("")
                ForEach(filterValues(index?.genres, selected: criteria.genre), id: \.self) { genre in
                    Text(genre).tag(genre)
                }
            }

            Picker("Store", selection: binding(for: $criteria.store)) {
                Text("Any Store").tag("")
                ForEach(filterValues(index?.stores, selected: criteria.store), id: \.self) { storeName in
                    Text(storeDisplayName(storeName)).tag(storeName)
                }
            }

            if criteria.hasFilters {
                Divider()
                Button("Clear Filters") {
                    clearFilters()
                }
            }
        } label: {
            Label("Filters", systemImage: criteria.hasFilters ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle")
        }
        .accessibilityValue(criteria.hasFilters ? "Active" : "None")
    }

    private var sortMenu: some View {
        Menu {
            Picker("Sort", selection: $criteria.sort) {
                ForEach(CatalogSortMode.allCases) { mode in
                    Label(mode.title, systemImage: mode.icon).tag(mode)
                }
            }
            .pickerStyle(.inline)
        } label: {
            Label("Sort", systemImage: "arrow.up.arrow.down")
        }
        .accessibilityValue(criteria.sort.title)
    }

    private func filterValues(_ values: [String]?, selected: String?) -> [String] {
        let values = values ?? []
        guard let selected, !values.contains(selected) else { return values }
        return [selected] + values
    }

    private var activeFilterChips: [CatalogFilterChip] {
        var chips: [CatalogFilterChip] = []
        if criteria.favoritesOnly {
            chips.append(CatalogFilterChip(label: "Favorites") {
                criteria.favoritesOnly = false
            })
        }
        if criteria.touchControlsOnly {
            chips.append(CatalogFilterChip(label: "Touch Controls") { criteria.touchControlsOnly = false })
        }
        if let platform = criteria.platform {
            chips.append(CatalogFilterChip(label: platform) {
                criteria.platform = nil
            })
        }
        if let genre = criteria.genre {
            chips.append(CatalogFilterChip(label: genre) {
                criteria.genre = nil
            })
        }
        if let storefront = criteria.store {
            chips.append(CatalogFilterChip(label: storeDisplayName(storefront)) {
                criteria.store = nil
            })
        }
        return chips
    }

    private var searchQuery: String {
        store.searchText.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private var catalogRequest: BrowseCatalogRequest {
        BrowseCatalogRequest(revision: store.catalogRevision, accountGeneration: store.catalogAccountGeneration,
                             query: searchQuery, criteria: criteria,
                             favoriteIDs: criteria.favoritesOnly ? store.settings.favoriteGameIds : [],
                             remoteResults: store.remoteSearchResults)
    }

    @MainActor
    private func updateCatalog(_ request: BrowseCatalogRequest) async {
        guard request == catalogRequest, snapshot?.request != request else { return }
        let cachedIndex = snapshot.flatMap { $0.request.canReuseIndex(for: request) ? $0.index : nil }
        let catalog = store.allGames
        let imported = store.importedGames
        let work = Task.detached(priority: .userInitiated) {
            let index = try cachedIndex ?? BrowseCatalogIndex(catalog: catalog, imported: imported)
            return try BrowseCatalogSnapshot(request: request, index: index)
        }
        let result = try? await withTaskCancellationHandler {
            try await work.value
        } onCancel: {
            work.cancel()
        }
        guard let result, !Task.isCancelled, request == catalogRequest else { return }
        snapshot = result
    }

    private var hasNarrowingFilters: Bool { !searchQuery.isEmpty || criteria.hasFilters }

    private func binding(for optional: Binding<String?>) -> Binding<String> {
        Binding(
            get: { optional.wrappedValue ?? "" },
            set: { optional.wrappedValue = $0.isEmpty ? nil : $0 }
        )
    }

    private func clearFilters() {
        criteria = BrowseCatalogCriteria(sort: criteria.sort)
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

struct BrowseCatalogCriteria: Equatable, Sendable {
    var genre: String?
    var platform: String?
    var store: String?
    var favoritesOnly = false
    var touchControlsOnly = false
    var sort: CatalogSortMode = .title

    var hasFilters: Bool {
        genre != nil || platform != nil || store != nil || favoritesOnly || touchControlsOnly
    }
}

struct BrowseCatalogRequest: Equatable, Sendable {
    let revision: UUID
    let accountGeneration: UUID
    let query: String
    let criteria: BrowseCatalogCriteria
    let favoriteIDs: [String]
    let remoteResults: [CloudGame]

    func canReuseIndex(for request: Self) -> Bool {
        accountGeneration == request.accountGeneration && revision == request.revision
    }

    func canDisplayResults(for request: Self) -> Bool {
        // Keep the existing list while refreshing its source or adding server matches.
        accountGeneration == request.accountGeneration && query == request.query
            && criteria == request.criteria && favoriteIDs == request.favoriteIDs
    }
}

struct BrowseCatalogSnapshot: Sendable {
    let request: BrowseCatalogRequest
    let index: BrowseCatalogIndex
    let games: [CloudGame]

    init(request: BrowseCatalogRequest, index: BrowseCatalogIndex) throws {
        self.request = request
        self.index = index
        games = try index.games(matching: request)
    }

    var countTitle: String {
        let total = index.totalCount
        if games.count == total {
            return total == 1 ? "1 Game" : "\(total) Games"
        }
        return "\(games.count) / \(total) Games"
    }
}

struct BrowseCatalogIndex: Sendable {
    private struct Entry: Sendable {
        let game: CloudGame
        let identity: String
        let stores: [String]
        let claimsTouchSupport: Bool
    }

    private struct IndexedGame: Sendable {
        let entry: Entry
        let searchText: String
    }

    private let entries: [IndexedGame]
    let genres: [String]
    let platforms: [String]
    let stores: [String]

    var totalCount: Int { entries.count }

    init(catalog: [CloudGame], imported: [CloudGame]) throws {
        var identities = Set<String>()
        var genres = Set<String>()
        var platforms = Set<String>()
        var stores = Set<String>()
        var entries: [IndexedGame] = []
        entries.reserveCapacity(catalog.count + imported.count)

        for game in catalog + imported {
            try Task.checkCancellation()
            let identity = catalogStableGameKey(game)
            guard identities.insert(identity).inserted else { continue }
            let entry = Self.entry(for: game, identity: identity)
            entries.append(IndexedGame(entry: entry, searchText: catalogSearchText(for: game)))
            stores.formUnion(entry.stores)
            if !game.genre.isEmpty { genres.insert(game.genre) }
            if !game.platform.isEmpty { platforms.insert(game.platform) }
        }

        self.entries = entries
        self.genres = genres.sorted()
        self.platforms = platforms.sorted()
        self.stores = stores.sorted()
    }

    func games(matching request: BrowseCatalogRequest) throws -> [CloudGame] {
        let search = CatalogSearchQuery(request.query)
        let criteria = request.criteria
        let favorites = Set(request.favoriteIDs)
        let includeRemote = !search.isEmpty && !request.remoteResults.isEmpty
        var matchedIdentities = Set<String>()
        var games: [CloudGame] = []

        func matchesFilters(_ entry: Entry) -> Bool {
            (criteria.genre == nil || entry.game.genre == criteria.genre)
                && (criteria.platform == nil || entry.game.platform == criteria.platform)
                && (criteria.store.map { entry.stores.contains($0) } ?? true)
                && (!criteria.favoritesOnly || favorites.contains(entry.game.id))
                && (!criteria.touchControlsOnly || entry.claimsTouchSupport)
        }

        for indexed in entries {
            try Task.checkCancellation()
            guard search.matches(indexed.searchText) else { continue }
            let entry = indexed.entry
            // A local search match has priority even when a secondary filter hides it.
            if includeRemote { matchedIdentities.insert(entry.identity) }
            if matchesFilters(entry) { games.append(entry.game) }
        }
        if includeRemote {
            for game in request.remoteResults {
                try Task.checkCancellation()
                let identity = catalogStableGameKey(game)
                guard matchedIdentities.insert(identity).inserted else { continue }
                let entry = Self.entry(for: game, identity: identity)
                if matchesFilters(entry) { games.append(game) }
            }
        }
        let sorted = try criteria.sort.sorted(games)
        try Task.checkCancellation()
        return sorted
    }

    private static func entry(for game: CloudGame, identity: String) -> Entry {
        Entry(game: game, identity: identity, stores: gameResolvedStores(game: game),
              claimsTouchSupport: NativeTouchSupport.catalogClaimsTouchSupport(game))
    }
}

enum CatalogSortMode: String, CaseIterable, Identifiable, Sendable {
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

    func sorted(_ games: [CloudGame]) throws -> [CloudGame] {
        switch self {
        case .title:
            return games.sorted { $0.title.localizedCaseInsensitiveCompare($1.title) == .orderedAscending }
        case .lastPlayed:
            let datedGames: [(game: CloudGame, date: Date)] = try games.map { game in
                try Task.checkCancellation()
                return (game: game, date: game.lastPlayedInstant ?? .distantPast)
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
