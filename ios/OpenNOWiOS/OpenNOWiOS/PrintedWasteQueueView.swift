import SwiftUI
import Network

struct GameLaunchRequest: Identifiable, Equatable {
    let game: CloudGame
    let launchOption: GameLaunchOption?

    var id: String {
        "\(game.id)-\(launchOption?.id ?? "auto")"
    }
}

struct PrintedWasteZone: Identifiable, Equatable {
    let id: String
    let title: String
    let region: String
    let regionLabel: String
    let queuePosition: Int
    let etaMs: Double?
    let zoneUrl: String
    var pingMs: Int?
    var isMeasuring: Bool
    let regionSuffix: String
    let gpuTier: String?
    var lastUpdated: TimeInterval? = nil

    init(
        id: String,
        title: String? = nil,
        region: String,
        regionLabel: String? = nil,
        queuePosition: Int,
        etaMs: Double?,
        zoneUrl: String,
        pingMs: Int?,
        isMeasuring: Bool,
        regionSuffix: String,
        gpuTier: String? = nil
    ) {
        self.id = id
        self.title = title ?? id
        self.region = region
        self.regionLabel = regionLabel ?? region
        self.queuePosition = queuePosition
        self.etaMs = etaMs
        self.zoneUrl = zoneUrl
        self.pingMs = pingMs
        self.isMeasuring = isMeasuring
        self.regionSuffix = regionSuffix
        self.gpuTier = gpuTier
    }
}

enum PrintedWasteQueueFreshness {
    static func isFresh(_ updatedAt: TimeInterval, now: TimeInterval = Date().timeIntervalSince1970) -> Bool {
        updatedAt.isFinite && now.isFinite && updatedAt > 0 && updatedAt <= now && updatedAt >= now - 1800
    }
}

enum PrintedWasteQueuePresentation {
    static func estimatedWait(etaMs: Double?) -> String? {
        guard let etaMs, etaMs.isFinite, etaMs >= 0 else { return nil }
        if etaMs < 60_000 { return "Under 1 min" }
        if etaMs >= 86_400_000 { return "24+ hr" }
        let minutes = Int(ceil(etaMs / 60_000))
        if minutes < 60 { return "\(minutes) min" }
        let hours = minutes / 60
        let remaining = minutes % 60
        return remaining > 0 ? "\(hours) hr \(remaining) min" : "\(hours) hr"
    }

    /// A latency reading only once the picker has measured one; never an estimate.
    static func pingLabel(pingMs: Int?, isMeasuring: Bool) -> String {
        if isMeasuring { return "Testing" }
        if let pingMs { return "\(pingMs) ms" }
        return "Latency unavailable"
    }
}

private struct PrintedWasteLocation: Identifiable {
    let title: String
    let primary: PrintedWasteZone
    let zoneIDs: Set<String>
    let alternateCount: Int
    let gpuTier: String?
    var id: String { title }
}

private extension String {
    var nonEmpty: String? { isEmpty ? nil : self }
}

enum StreamZonePolicy {
    static let blockedZoneIDs: Set<String> = []
    static let blockedZoneMessage = "This server is temporarily unavailable on iOS. Choose another server or Automatic."

    static func isBlocked(_ value: String?) -> Bool {
        guard let zoneID = normalizedZoneID(from: value) else { return false }
        return blockedZoneIDs.contains(zoneID)
    }

    private static func normalizedZoneID(from value: String?) -> String? {
        guard let value else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }

        let host = URLComponents(string: trimmed)?.host
            ?? trimmed
                .replacingOccurrences(of: "https://", with: "", options: [.caseInsensitive, .anchored])
                .replacingOccurrences(of: "http://", with: "", options: [.caseInsensitive, .anchored])
                .split(separator: "/", maxSplits: 1)
                .first
                .map(String.init)
        return host?
            .split(separator: ".", maxSplits: 1)
            .first
            .map { String($0).uppercased() }
    }
}

func recommendedPrintedWasteZone(in zones: [PrintedWasteZone]) -> PrintedWasteZone? {
    let allowedZones = zones.filter {
        !StreamZonePolicy.isBlocked($0.id) && !StreamZonePolicy.isBlocked($0.zoneUrl)
    }
    guard !allowedZones.isEmpty else { return nil }
    let pingedZones = allowedZones.filter { $0.pingMs != nil }
    let candidates = pingedZones.isEmpty ? allowedZones : pingedZones
    let maxPing = max(candidates.compactMap(\.pingMs).max() ?? 1, 1)
    let maxQueue = max(candidates.map(\.queuePosition).max() ?? 1, 1)
    let queueAware = candidates.min { lhs, rhs in
        let lhsScore = printedWasteScore(lhs, maxPing: maxPing, maxQueue: maxQueue)
        let rhsScore = printedWasteScore(rhs, maxPing: maxPing, maxQueue: maxQueue)
        if lhsScore != rhsScore { return lhsScore < rhsScore }
        let lhsPing = lhs.pingMs ?? .max
        let rhsPing = rhs.pingMs ?? .max
        if lhsPing != rhsPing { return lhsPing < rhsPing }
        return lhs.queuePosition < rhs.queuePosition
    }
    if (queueAware?.pingMs ?? 0) <= 100 { return queueAware }
    return candidates.min {
        if $0.pingMs != $1.pingMs { return ($0.pingMs ?? .max) < ($1.pingMs ?? .max) }
        if $0.queuePosition != $1.queuePosition { return $0.queuePosition < $1.queuePosition }
        return $0.id < $1.id
    }
}

private func printedWasteScore(_ zone: PrintedWasteZone, maxPing: Int, maxQueue: Int) -> Double {
    (Double(zone.pingMs ?? maxPing) / Double(maxPing)) * 0.75
        + (Double(zone.queuePosition) / Double(maxQueue)) * 0.25
}

func printedWasteRegionalURL(zoneId: String, title: String?, regions: [StreamRegion]) -> String? {
    guard zoneId.hasPrefix("NP-"), !zoneId.hasPrefix("NPA-"),
          let title = title?.trimmingCharacters(in: .whitespacesAndNewlines),
          !title.isEmpty else { return nil }
    func locationKey(_ value: String) -> String {
        value.trimmingCharacters(in: .whitespacesAndNewlines)
            .replacingOccurrences(
                of: #"\s*(?:\((?:usa|canada)\)|[12])$"#,
                with: "",
                options: [.regularExpression, .caseInsensitive]
            )
            .lowercased()
    }
    let wanted = locationKey(title.caseInsensitiveCompare("Mumbai") == .orderedSame ? "India" : title)
    for region in regions where locationKey(region.name) == wanted {
        guard let url = URLComponents(string: region.url),
              url.scheme?.lowercased() == "https",
              let host = url.host?.lowercased(),
              !host.hasPrefix("np-"),
              host.hasSuffix(".cloudmatchbeta.nvidiagrid.net"),
              url.port == nil || url.port == 443,
              url.path.isEmpty || url.path == "/",
              url.query == nil,
              url.fragment == nil else { continue }
        return "https://\(host)/"
    }
    return nil
}

struct PrintedWasteQueueView: View {
    @Environment(\.dismiss) private var dismiss
    @Environment(\.horizontalSizeClass) private var horizontalSizeClass
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.openNowTheme) private var theme
    @EnvironmentObject private var store: OpenNOWStore

    let game: CloudGame
    let onConfirm: (String?) -> Void
    #if DEBUG
    var usesPreviewServers = false
    #endif

    @State private var zones: [PrintedWasteZone] = []
    @State private var regionGroups: [(region: String, locations: [PrintedWasteLocation])] = []
    @State private var loadGeneration = UUID()
    @State private var routingPreference: RoutingPreference = .auto
    @State private var selectedZoneId: String?
    @State private var isLoading = true
    @State private var fetchError: String?
    @State private var lastAutoZoneId: String?
    @State private var lastClosestZoneId: String?

    private enum RoutingPreference: Hashable {
        case auto
        case closest
        case manual

        var title: String {
            switch self {
            case .auto: return "Automatic"
            case .closest: return "Closest"
            case .manual: return "Manual"
            }
        }
    }

    private var isTestingPings: Bool {
        zones.contains(where: \.isMeasuring)
    }

    private var computedAutoZone: PrintedWasteZone? {
        recommendedPrintedWasteZone(in: zones)
    }

    private var autoZone: PrintedWasteZone? {
        if isTestingPings,
           let lastAutoZoneId,
           let savedAutoZone = zones.first(where: { $0.id == lastAutoZoneId }) {
            return savedAutoZone
        }
        return computedAutoZone
    }

    private var computedClosestZone: PrintedWasteZone? {
        zones
            .filter { $0.pingMs != nil }
            .min { ($0.pingMs ?? .max) < ($1.pingMs ?? .max) }
    }

    private var closestZone: PrintedWasteZone? {
        if isTestingPings,
           let lastClosestZoneId,
           let savedClosestZone = zones.first(where: { $0.id == lastClosestZoneId }) {
            return savedClosestZone
        }
        return computedClosestZone
    }

    private func groupedZones(_ zones: [PrintedWasteZone]) -> [(region: String, locations: [PrintedWasteLocation])] {
        let maxPing = max(zones.compactMap(\.pingMs).max() ?? 1, 1)
        let maxQueue = max(zones.map(\.queuePosition).max() ?? 1, 1)
        let locations = Dictionary(grouping: zones, by: \.title).map { title, variants in
            let ordered = variants.sorted {
                let lhs = printedWasteScore($0, maxPing: maxPing, maxQueue: maxQueue)
                let rhs = printedWasteScore($1, maxPing: maxPing, maxQueue: maxQueue)
                return lhs == rhs ? $0.id < $1.id : lhs < rhs
            }
            let primary = ordered[0]
            return PrintedWasteLocation(
                title: title,
                primary: primary,
                zoneIDs: Set(variants.map(\.id)),
                alternateCount: variants.count - 1,
                gpuTier: variants.contains { $0.gpuTier == "RTX 5080" } ? "RTX 5080" : variants.compactMap(\.gpuTier).first
            )
        }
        return Dictionary(grouping: locations, by: { $0.primary.regionLabel })
            .map { region, locations in
                (region: region, locations: locations.sorted {
                    let lhs = printedWasteScore($0.primary, maxPing: maxPing, maxQueue: maxQueue)
                    let rhs = printedWasteScore($1.primary, maxPing: maxPing, maxQueue: maxQueue)
                    return lhs == rhs ? $0.title < $1.title : lhs < rhs
                })
            }
            .sorted {
                let lhs = printedWasteScore($0.locations[0].primary, maxPing: maxPing, maxQueue: maxQueue)
                let rhs = printedWasteScore($1.locations[0].primary, maxPing: maxPing, maxQueue: maxQueue)
                return lhs == rhs ? $0.region < $1.region : lhs < rhs
            }
    }

    private var selectedZoneUrl: String? {
        switch routingPreference {
        case .auto:
            return autoZone?.zoneUrl
        case .closest:
            return closestZone?.zoneUrl ?? autoZone?.zoneUrl
        case .manual:
            return zones.first(where: { $0.id == selectedZoneId })?.zoneUrl ?? autoZone?.zoneUrl
        }
    }

    private var selectedRoutingZone: PrintedWasteZone? {
        switch routingPreference {
        case .auto:
            return autoZone
        case .closest:
            return closestZone ?? autoZone
        case .manual:
            return zones.first(where: { $0.id == selectedZoneId }) ?? autoZone
        }
    }

    private var gutter: CGFloat { OpenNOWSpacing.gutter(horizontalSizeClass) }

    var body: some View {
        VStack(spacing: 0) {
            header
            Group {
                if isLoading {
                    loadingState
                } else if let fetchError {
                    errorState(fetchError)
                } else if zones.isEmpty {
                    emptyState
                } else {
                    zoneList
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        // Desktop's dialog is at most 760 wide; on iPad the rows would otherwise run the
        // whole width of the sheet.
        .frame(maxWidth: 720)
        .frame(maxWidth: .infinity)
        .background(theme.shell.ignoresSafeArea())
        .presentationDragIndicator(.visible)
        .task {
            #if DEBUG
            if usesPreviewServers || ProcessInfo.processInfo.arguments.contains("--opennow-server-picker-preview") {
                zones = [
                    ("NP-PDX-01", "US Northwest", "North America", 18, 23),
                    ("NP-LAX-02", "US Southwest", "North America", 32, 48),
                    ("NP-LAX-03", "US Southwest", "North America", 20, 48),
                    ("NP-CHI-01", "US Midwest", "North America", 44, 76),
                    ("NP-LON-01", "London", "Europe", 12, 143)
                ].map { id, title, region, queue, ping in
                    PrintedWasteZone(id: id, title: title, region: region, regionLabel: region,
                        queuePosition: queue, etaMs: Double(queue) * 60000,
                        zoneUrl: "https://\(id.lowercased()).cloudmatchbeta.nvidiagrid.net",
                        pingMs: ping, isMeasuring: false, regionSuffix: "", gpuTier: "RTX 4080")
                }
                regionGroups = groupedZones(zones)
                isLoading = false
                return
            }
            #endif
            await loadZones()
        }
    }

    /// The sheet's title and Cancel, as `DesktopQueueSelector`'s header row.
    private var header: some View {
        HStack(alignment: .center, spacing: 12) {
            Text("Server")
                .font(.openNow.sheetTitle)
                .tracking(OpenNOWTracking.sheetTitle)
                .foregroundStyle(theme.label)
                .lineLimit(2)
                .frame(maxWidth: .infinity, alignment: .leading)
                .accessibilityAddTraits(.isHeader)
            Button("Cancel") {
                dismiss()
            }
            .buttonStyle(.openNowSecondary)
            .keyboardShortcut(.cancelAction)
        }
        .padding(.horizontal, gutter)
        .padding(.top, 20)
        .padding(.bottom, 8)
    }

    private var loadingState: some View {
        VStack(spacing: 16) {
            ProgressView()
                .controlSize(.large)
                .tint(theme.textMuted)
            Text("Checking servers")
                .font(.openNow.rowTitle)
                .foregroundStyle(theme.label)
            providerDefaultButton(fullWidth: false)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .center)
        .padding(32)
    }

    private func errorState(_ message: String) -> some View {
        OpenNOWUnavailableView("Unable to Load Servers", systemImage: "exclamationmark.triangle") {
            Text(message)
        } actions: {
            VStack(spacing: 10) {
                Button("Try Again") {
                    Task { await loadZones() }
                }
                .buttonStyle(.openNowPrimary)
                providerDefaultButton(fullWidth: false)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var emptyState: some View {
        OpenNOWUnavailableView("No Servers Available", systemImage: "network.slash") {
            Text("No routing data is available right now.")
        } actions: {
            providerDefaultButton(fullWidth: false)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    /// `inFooter` gives it Launch's height (in the footer's fixed-height groups only, as the label
    /// takes any height it is offered) and, stacked, the full width.
    private func providerDefaultButton(fullWidth: Bool, inFooter: Bool = false) -> some View {
        Button {
            onConfirm(nil)
            dismiss()
        } label: {
            if inFooter {
                OpenNOWConfirmButtonLabel("Use Provider Default")
                    .frame(maxWidth: fullWidth ? .infinity : nil)
            } else {
                Text("Use Provider Default")
            }
        }
        .buttonStyle(.openNowSecondary)
        .accessibilityHint("Let GeForce NOW choose a server without PrintedWaste routing data")
    }

    private var zoneList: some View {
        let selected = selectedRoutingZone
        let recommended = autoZone
        return ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                VStack(alignment: .leading, spacing: 8) {
                    launchSummary
                    Text("Estimates by PrintedWaste")
                        .font(OpenNOWFont.mono(12, bold: false, relativeTo: .caption))
                        .foregroundStyle(theme.textMuted)
                        .padding(.horizontal, 4)
                }
                OpenNOWSegmented(
                    selection: $routingPreference,
                    options: [RoutingPreference.auto, .closest, .manual].map {
                        OpenNOWOption(value: $0, label: $0.title)
                    },
                    accessibilityLabel: "Routing")
                ForEach(regionGroups, id: \.region) { group in
                    locationGroup(group, selected: selected, recommended: recommended)
                }
                if dynamicTypeSize.isAccessibilitySize {
                    // Two pinned buttons would take half the screen at these sizes; Launch stays
                    // pinned and this one ends the list.
                    providerDefaultButton(fullWidth: false)
                        .frame(maxWidth: .infinity)
                }
            }
            .padding(.horizontal, gutter)
            .padding(.top, 8)
            .padding(.bottom, 24)
        }
        .refreshable { await loadZones() }
        .safeAreaInset(edge: .bottom, spacing: 0) { launchFooter }
    }

    private func locationGroup(
        _ group: (region: String, locations: [PrintedWasteLocation]),
        selected: PrintedWasteZone?, recommended: PrintedWasteZone?
    ) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            OpenNOWSectionHeader(group.region)
                .padding(.horizontal, 4)
            ForEach(group.locations) { location in
                let isSelected = selected.map { location.zoneIDs.contains($0.id) } ?? false
                Button {
                    selectedZoneId = location.primary.id
                    routingPreference = .manual
                } label: {
                    ZoneRow(
                        zone: selected.flatMap { location.zoneIDs.contains($0.id) ? $0 : nil } ?? location.primary,
                        title: location.title, alternateCount: location.alternateCount,
                        gpuTier: location.gpuTier,
                        isSelected: isSelected,
                        isAuto: recommended.map { location.zoneIDs.contains($0.id) } ?? false
                    )
                }
                .buttonStyle(ZoneRowButtonStyle(isSelected: isSelected))
                .accessibilityAddTraits(isSelected ? .isSelected : [])
                .accessibilityHint("Select this location manually")
            }
        }
    }

    private var launchSummary: some View {
        OpenNOWGlassPanel(radius: OpenNOWRadius.card, strong: true, padding: 14) {
            HStack(spacing: 14) {
                GameArtworkView(game: game, iconSize: 26, fit: true)
                    .frame(width: 48, height: 72)
                    .clipShape(RoundedRectangle(cornerRadius: OpenNOWRadius.control, style: .continuous))
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 4) {
                    Text(game.title)
                        .font(.openNow.rowTitle)
                        .foregroundStyle(theme.label)
                        .lineLimit(2)
                    Text(selectedRoutingZone?.title ?? "Automatic")
                        .font(.openNow.caption)
                        .foregroundStyle(theme.textMuted)
                    if let updatedAt = selectedRoutingZone?.lastUpdated, updatedAt.isFinite {
                        Text("Updated \(Date(timeIntervalSince1970: updatedAt), style: .relative) ago")
                            .font(.openNow.monoSubtitle)
                            .tracking(OpenNOWTracking.monoSubtitle)
                            .foregroundStyle(theme.textMuted)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .accessibilityElement(children: .combine)
        }
    }

    private var launchButton: some View {
        Button {
            if let updatedAt = selectedRoutingZone?.lastUpdated,
               !PrintedWasteQueueFreshness.isFresh(updatedAt) {
                Task { await loadZones() }
                return
            }
            onConfirm(selectedZoneUrl)
            dismiss()
        } label: {
            HStack(spacing: 8) {
                Text("Launch")
                Image(systemName: "arrow.right")
                    .accessibilityHidden(true)
            }
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(.openNowPrimary)
        .disabled(selectedZoneUrl == nil)
    }

    private var launchFooter: some View {
        VStack(spacing: 10) {
            if isTestingPings {
                HStack(spacing: 8) {
                    ProgressView()
                        .controlSize(.small)
                        .tint(theme.textMuted)
                    Text("Measuring latency")
                        .font(.openNow.caption)
                        .foregroundStyle(theme.textMuted)
                    Spacer()
                }
            }

            if routingPreference == .manual,
               let selectedPing = selectedRoutingZone?.pingMs,
               let nearestPing = closestZone?.pingMs, selectedPing > nearestPing {
                Label("Higher latency than Closest", systemImage: "exclamationmark.triangle")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.warningText)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            // Side by side and one height, as on desktop; stacked, Launch first, when they do
            // not fit. At accessibility sizes only Launch is pinned (see `zoneList`).
            if dynamicTypeSize.isAccessibilitySize {
                launchButton
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 10) {
                        providerDefaultButton(fullWidth: false, inFooter: true)
                            .fixedSize(horizontal: true, vertical: false)
                        launchButton
                    }
                    .fixedSize(horizontal: false, vertical: true)
                    VStack(spacing: 10) {
                        launchButton
                        providerDefaultButton(fullWidth: true, inFooter: true)
                    }
                    .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .padding(.horizontal, gutter)
        .padding(.top, 12)
        .padding(.bottom, 8)
        .frame(maxWidth: .infinity)
        .background {
            theme.shell
                .overlay(alignment: .top) { theme.seam.frame(height: 1) }
                .ignoresSafeArea(edges: .bottom)
        }
    }

    private func loadZones() async {
        let generation = UUID()
        loadGeneration = generation
        isLoading = true
        fetchError = nil
        do {
            async let queueResponse = fetchQueueResponse()
            async let mappingResponse = fetchMappingResponse()
            async let regionResponse = store.queueRegions()
            let (queue, mapping, regions) = try await (queueResponse, mappingResponse, regionResponse)
            try Task.checkCancellation()
            guard generation == loadGeneration else { return }
            guard !regions.isEmpty else {
                throw NSError(domain: "PrintedWaste", code: 3,
                    userInfo: [NSLocalizedDescriptionKey: "GeForce NOW regional routes are unavailable. Try again shortly."])
            }
            let previousZonesById = Dictionary(uniqueKeysWithValues: zones.map { ($0.id, $0) })
            let nukedZones = Set(mapping.data.compactMap { entry in
                entry.value.nuked == true ? entry.key : nil
            })

            zones = queue.data
                .filter { zoneId, zone in
                    PrintedWasteQueueFreshness.isFresh(zone.LastUpdated)
                        && Self.isStandardZone(zoneId)
                        && !nukedZones.contains(zoneId)
                        && !StreamZonePolicy.isBlocked(zoneId)
                }
                .compactMap { zoneId, zone -> PrintedWasteZone? in
                    guard let routingURL = printedWasteRegionalURL(
                        zoneId: zoneId,
                        title: mapping.data[zoneId]?.title,
                        regions: regions
                    ) else { return nil }
                    let components = zone.Region
                        .split(separator: "-", maxSplits: 1)
                        .map { String($0) }
                    let region = components.first ?? zone.Region
                    let suffix = components.count > 1 ? components[1] : zone.Region
                    var selectable = PrintedWasteZone(
                        id: zoneId,
                        title: mapping.data[zoneId]?.title?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty ?? zoneId,
                        region: region,
                        regionLabel: mapping.data[zoneId]?.region?.trimmingCharacters(in: .whitespacesAndNewlines).nonEmpty
                            ?? (Self.regionMeta[region]?.label ?? region),
                        queuePosition: zone.QueuePosition,
                        etaMs: zone.eta,
                        zoneUrl: routingURL,
                        pingMs: previousZonesById[zoneId]?.pingMs,
                        isMeasuring: true,
                        regionSuffix: suffix,
                        gpuTier: mapping.data[zoneId]?.is5080Server == true ? "RTX 5080" :
                            (mapping.data[zoneId]?.is4080Server == true ? "RTX 4080" : nil)
                    )
                    selectable.lastUpdated = zone.LastUpdated
                    return selectable
                }
                .sorted { lhs, rhs in
                    if lhs.region == rhs.region {
                        return lhs.queuePosition < rhs.queuePosition
                    }
                    return lhs.region < rhs.region
                }

            guard !zones.isEmpty else {
                throw NSError(domain: "PrintedWaste", code: 4,
                    userInfo: [NSLocalizedDescriptionKey: "No selectable server has an advertised GeForce NOW route."])
            }
            if selectedZoneId == nil {
                selectedZoneId = autoZone?.id
            }
            regionGroups = groupedZones(zones)
            isLoading = false
            await measurePings(generation: generation)
        } catch is CancellationError {
            guard generation == loadGeneration else { return }
            isLoading = false
            return
        } catch let nsError as NSError
            where nsError.domain == NSURLErrorDomain && nsError.code == NSURLErrorCancelled {
            guard generation == loadGeneration else { return }
            isLoading = false
            return
        } catch {
            guard generation == loadGeneration else { return }
            isLoading = false
            fetchError = error.localizedDescription
        }
    }

    private func measurePings(generation: UUID) async {
        // Variants at a location share a regional route. Probe each route once, with a bounded
        // worker pool, and publish one snapshot per batch instead of rebuilding for every socket.
        let routes = Array(Set(zones.map(\.zoneUrl))).sorted()
        let maxConcurrentPings = 6
        lastAutoZoneId = computedAutoZone?.id
        lastClosestZoneId = computedClosestZone?.id
        for start in stride(from: 0, to: routes.count, by: maxConcurrentPings) {
            guard !Task.isCancelled, generation == loadGeneration else { return }
            let batch = Array(routes[start..<min(start + maxConcurrentPings, routes.count)])
            let results = await withTaskGroup(of: (String, Int?).self) { group in
                for route in batch {
                    group.addTask { (route, await Self.measurePing(to: route)) }
                }
                var results: [String: Int?] = [:]
                for await (route, ping) in group {
                    results[route] = .some(ping)
                    if Task.isCancelled { group.cancelAll() }
                }
                return results
            }
            guard !Task.isCancelled, generation == loadGeneration else { return }
            var updated = zones
            for index in updated.indices {
                if let result = results[updated[index].zoneUrl] {
                    updated[index].pingMs = result
                    updated[index].isMeasuring = false
                }
            }
            zones = updated
            // Keep rows in place during measurement. Reorder once at completion.
            let refreshed = groupedZones(updated)
            let locations = Dictionary(uniqueKeysWithValues: refreshed.flatMap(\.locations).map { ($0.id, $0) })
            regionGroups = regionGroups.map { group in
                (region: group.region, locations: group.locations.compactMap { locations[$0.id] })
            }
        }
        persistRoutingRecommendations()
        regionGroups = groupedZones(zones)
    }

    private func persistRoutingRecommendations() {
        guard !isTestingPings else { return }
        lastAutoZoneId = computedAutoZone?.id
        lastClosestZoneId = computedClosestZone?.id
    }

    private static func measurePing(to zoneUrl: String) async -> Int? {
        guard let url = URL(string: zoneUrl),
              let host = url.host(),
              let port = NWEndpoint.Port(rawValue: UInt16(url.port ?? (url.scheme == "https" ? 443 : 80))) else {
            return nil
        }

        guard !Task.isCancelled else { return nil }
        _ = await tcpProbe(host: host, port: port, timeout: 1.5)

        var samples: [Double] = []
        for sampleIndex in 0..<2 {
            guard !Task.isCancelled else { return nil }
            if sampleIndex > 0 {
                do { try await Task.sleep(nanoseconds: 100_000_000) } catch { return nil }
            }
            if let sample = await tcpProbe(host: host, port: port, timeout: 1.5) {
                samples.append(sample)
            }
        }

        guard !samples.isEmpty else { return nil }
        let average = samples.reduce(0, +) / Double(samples.count)
        return Int(average.rounded())
    }

    private static func tcpProbe(host: String, port: NWEndpoint.Port, timeout: TimeInterval) async -> Double? {
        await withCheckedContinuation { continuation in
            let connection = NWConnection(host: NWEndpoint.Host(host), port: port, using: .tcp)
            let start = Date()
            let completionState = TCPProbeCompletionState()

            @Sendable
            func finish(_ sample: Double?) {
                guard completionState.markFinished() else { return }

                connection.stateUpdateHandler = nil
                connection.cancel()
                continuation.resume(returning: sample)
            }

            connection.stateUpdateHandler = { state in
                switch state {
                case .ready:
                    finish(Date().timeIntervalSince(start) * 1000)
                case .failed, .cancelled:
                    finish(nil)
                default:
                    break
                }
            }

            connection.start(queue: .global(qos: .utility))
            DispatchQueue.global(qos: .utility).asyncAfter(deadline: .now() + timeout) {
                finish(nil)
            }
        }
    }

    private static func isStandardZone(_ zoneId: String) -> Bool {
        zoneId.hasPrefix("NP-") && !zoneId.hasPrefix("NPA-")
    }

    private static let regionMeta: [String: (label: String, flag: String)] = [
        "US": ("North America", "🇺🇸"),
        "EU": ("Europe", "🇪🇺"),
        "JP": ("Japan", "🇯🇵"),
        "KR": ("South Korea", "🇰🇷"),
        "CA": ("Canada", "🇨🇦"),
        "THAI": ("Southeast Asia", "🇹🇭"),
        "MY": ("Malaysia", "🇲🇾")
    ]
}

/// A server location as `DesktopQueueSelector` draws one: a glass row with a seam, raised and
/// edged in `focus` when chosen. The check mark repeats the selection for anyone who cannot rely
/// on the colour.
private struct ZoneRowButtonStyle: ButtonStyle {
    let isSelected: Bool

    func makeBody(configuration: Configuration) -> some View {
        ZoneRowButtonBody(configuration: configuration, isSelected: isSelected)
    }
}

private struct ZoneRowButtonBody: View {
    let configuration: ButtonStyleConfiguration
    let isSelected: Bool

    @Environment(\.openNowTheme) private var theme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: OpenNOWRadius.tile, style: .continuous)
        let rest = reduceTransparency ? theme.panel : theme.glass
        configuration.label
            .background(isSelected ? theme.raisedStrong : configuration.isPressed ? theme.raised : rest, in: shape)
            .overlay(shape.strokeBorder(isSelected ? theme.focus : theme.seam, lineWidth: isSelected ? 1.5 : 1))
            .contentShape(shape)
            .openNowInteractive(shape, isPressed: configuration.isPressed, showsHover: !isSelected)
    }
}

/// "RECOMMENDED" in a mint capsule. Mint text only reads on dark; light uses the darkened green.
private struct RecommendedBadge: View {
    @Environment(\.openNowTheme) private var theme
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        Text("Recommended")
            .font(OpenNOWFont.mono(10, relativeTo: .caption2))
            .textCase(.uppercase)
            .tracking(0.8)
            .foregroundStyle(colorScheme == .light ? theme.successText : theme.mint)
            .lineLimit(1)
            .padding(.horizontal, 8)
            .frame(minHeight: 20)
            .background(theme.mint.opacity(colorScheme == .light ? 0.22 : 0.14), in: Capsule())
    }
}

private struct ZoneRow: View {
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize
    @Environment(\.openNowTheme) private var theme
    let zone: PrintedWasteZone
    let title: String
    let alternateCount: Int
    let gpuTier: String?
    let isSelected: Bool
    let isAuto: Bool

    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(title)
                    .font(.openNow.rowTitle)
                    .foregroundStyle(theme.label)
                    .fixedSize(horizontal: false, vertical: true)
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { metadata }
                    VStack(alignment: .leading, spacing: 4) { metadata }
                }
                if isAuto {
                    RecommendedBadge()
                        .padding(.top, 2)
                }
                if dynamicTypeSize.isAccessibilitySize {
                    connectionMetrics
                        .padding(.top, 4)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)

            if !dynamicTypeSize.isAccessibilitySize {
                connectionMetrics
                    .fixedSize(horizontal: true, vertical: false)
            }

            Image(systemName: isSelected ? "checkmark.circle.fill" : "circle")
                .font(.system(size: 20, weight: .medium))
                .foregroundStyle(isSelected ? theme.focus : theme.textFaint)
                .accessibilityHidden(true)
        }
        .multilineTextAlignment(.leading)
        .padding(.horizontal, 14)
        .padding(.vertical, 12)
        .frame(maxWidth: .infinity, minHeight: OpenNOWSpacing.hitTarget, alignment: .leading)
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder
    private var metadata: some View {
        Text(zone.queuePosition >= 0 ? "Queue \(zone.queuePosition)" : "Queue unavailable")
            .font(OpenNOWFont.nunito(13, .extraBold, relativeTo: .footnote))
            .foregroundStyle(zone.queuePosition >= 0 ? queueColor(zone.queuePosition) : theme.textMuted)
        if let gpuTier { detailText(gpuTier) }
        if alternateCount > 0 { detailText("\(alternateCount + 1) servers") }
    }

    private var connectionMetrics: some View {
        VStack(alignment: dynamicTypeSize.isAccessibilitySize ? .leading : .trailing, spacing: 4) {
            if let wait = PrintedWasteQueuePresentation.estimatedWait(etaMs: zone.etaMs) {
                Text("Est. \(wait)")
                    .font(.openNow.body)
                    .foregroundStyle(theme.label)
                    .accessibilityLabel("Estimated wait \(wait)")
            } else {
                Text("Wait unavailable")
                    .font(.openNow.caption)
                    .foregroundStyle(theme.textMuted)
            }
            pingBadge
        }
    }

    /// The measured round trip, only ever a number the picker probed itself (`pingMs`).
    private var pingBadge: some View {
        HStack(spacing: 3) {
            // Colour is never the only signal.
            if let level = pingLevel, level != .good, let glyph = level.glyph {
                Image(systemName: glyph).font(.caption2)
            }
            Text(PrintedWasteQueuePresentation.pingLabel(pingMs: zone.pingMs, isMeasuring: zone.isMeasuring))
                .font(zone.pingMs != nil && !zone.isMeasuring
                      ? OpenNOWFont.mono(13, relativeTo: .footnote) : .openNow.caption)
        }
        .lineLimit(1)
        .minimumScaleFactor(0.85)
        .foregroundStyle(pingBadgeColor)
    }

    private var pingLevel: StreamQualityLevel? {
        zone.pingMs.map(StreamQuality.serverPing)
    }

    /// Reads from the same ladder the in-stream HUD and the session report use. A latency the
    /// picker calls fine must not be one the HUD calls poor thirty seconds later.
    private var pingBadgeColor: Color {
        guard let level = pingLevel else { return theme.textMuted }
        return level.tint(theme) ?? theme.label
    }

    private func detailText(_ text: String) -> some View {
        Text(text)
            .font(.openNow.caption)
            .foregroundStyle(theme.textMuted)
            .lineLimit(1)
    }

    private func queueColor(_ queue: Int) -> Color {
        if queue <= 15 { return theme.label }
        if queue <= 40 { return theme.warningText }
        return theme.dangerText
    }
}

extension View {
    func printedWasteLaunchSheet(pendingLaunchRequest: Binding<GameLaunchRequest?>) -> some View {
        modifier(PrintedWasteLaunchSheetModifier(pendingLaunchRequest: pendingLaunchRequest))
    }
}

private struct PrintedWasteLaunchSheetModifier: ViewModifier {
    @EnvironmentObject private var store: OpenNOWStore
    @Binding var pendingLaunchRequest: GameLaunchRequest?
    @State private var confirmedLaunch: PendingLaunchRequest?

    func body(content: Content) -> some View {
        let sheetBinding = Binding<GameLaunchRequest?>(
            get: {
                store.shouldPresentPrintedWasteQueue ? pendingLaunchRequest : nil
            },
            set: { pendingLaunchRequest = $0 }
        )

        content
            .onChangeCompat(of: pendingLaunchRequest?.id) { _ in
                guard !store.shouldPresentPrintedWasteQueue,
                      let request = pendingLaunchRequest else { return }
                store.scheduleLaunch(game: request.game, zoneUrl: nil, launchOption: request.launchOption)
                pendingLaunchRequest = nil
            }
            .opennowBottomSheet(item: sheetBinding, heightFraction: 0.86, maxHeight: 720, onDismiss: {
                guard let request = confirmedLaunch else { return }
                confirmedLaunch = nil
                store.scheduleLaunch(game: request.game, zoneUrl: request.zoneUrl, launchOption: request.launchOption)
            }) { request in
                PrintedWasteQueueView(game: request.game) { selectedZoneUrl in
                    // A nil zone is an explicit provider-default choice, distinct from cancelling.
                    confirmedLaunch = PendingLaunchRequest(
                        game: request.game, zoneUrl: selectedZoneUrl, launchOption: request.launchOption
                    )
                }
                .environmentObject(store)
            }
    }
}

private final class TCPProbeCompletionState: @unchecked Sendable {
    private let lock = NSLock()
    private var didFinish = false

    func markFinished() -> Bool {
        lock.lock()
        defer { lock.unlock() }
        guard !didFinish else { return false }
        didFinish = true
        return true
    }
}

private struct PrintedWasteQueueResponse: Decodable {
    let status: Bool
    let data: [String: PrintedWasteQueueAPIEntry]
}

private struct PrintedWasteQueueAPIEntry: Decodable {
    let QueuePosition: Int
    let LastUpdated: TimeInterval
    let Region: String
    let eta: Double?

    enum CodingKeys: String, CodingKey {
        case QueuePosition
        case LastUpdated = "Last Updated"
        case Region
        case eta
    }
}

private struct PrintedWasteMappingResponse: Decodable {
    let status: Bool
    let data: [String: PrintedWasteMappingEntry]
}

private struct PrintedWasteMappingEntry: Decodable {
    let title: String?
    let region: String?
    let is4080Server: Bool?
    let is5080Server: Bool?
    let nuked: Bool?
}

private func fetchQueueResponse() async throws -> PrintedWasteQueueResponse {
    guard let url = URL(string: "https://api.printedwaste.com/gfn/queue/") else {
        throw NSError(domain: "PrintedWaste", code: 1, userInfo: [NSLocalizedDescriptionKey: "Invalid PrintedWaste queue URL"])
    }
    var request = URLRequest(url: url)
    request.setValue("opennow/1.0 iOS", forHTTPHeaderField: "User-Agent")
    request.timeoutInterval = 7
    let (data, response) = try await DiagnosticsHTTPRecorder.data(
        for: request,
        using: .shared,
        source: "PrintedWasteQueue"
    )
    guard let http = response as? HTTPURLResponse, http.statusCode == 200 else {
        throw NSError(domain: "PrintedWaste", code: 2, userInfo: [NSLocalizedDescriptionKey: "PrintedWaste queue request failed"])
    }
    let decoded = try JSONDecoder().decode(PrintedWasteQueueResponse.self, from: data)
    guard decoded.status else {
        throw NSError(domain: "PrintedWaste", code: 3, userInfo: [NSLocalizedDescriptionKey: "PrintedWaste queue returned status:false"])
    }
    return decoded
}

private func fetchMappingResponse() async throws -> PrintedWasteMappingResponse {
    guard let url = URL(string: "https://remote.printedwaste.com/config/GFN_SERVERID_TO_REGION_MAPPING") else {
        throw NSError(domain: "PrintedWaste", code: 4, userInfo: [NSLocalizedDescriptionKey: "Invalid PrintedWaste mapping URL"])
    }
    var request = URLRequest(url: url)
    request.setValue("opennow/1.0 iOS", forHTTPHeaderField: "User-Agent")
    request.timeoutInterval = 7
    let (data, response) = try await DiagnosticsHTTPRecorder.data(
        for: request,
        using: .shared,
        source: "PrintedWasteMapping"
    )
    guard let http = response as? HTTPURLResponse, http.statusCode == 200 else {
        throw NSError(domain: "PrintedWaste", code: 5, userInfo: [NSLocalizedDescriptionKey: "PrintedWaste mapping request failed"])
    }
    let decoded = try JSONDecoder().decode(PrintedWasteMappingResponse.self, from: data)
    guard decoded.status else {
        throw NSError(domain: "PrintedWaste", code: 6, userInfo: [NSLocalizedDescriptionKey: "PrintedWaste mapping returned status:false"])
    }
    return decoded
}
