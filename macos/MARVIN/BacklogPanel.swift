// BacklogPanel — the Project Backlog window (ADR-0044, ADR-0047, ADR-0063,
// ADR-0064).
//
// A project's backlog is hundreds of items, so the window is a browser, not a
// scroll of cards: a scope switch (Open / To review / Resolved), a search
// field, sort / group / filter menus, groups with a count and a disclosure,
// rows on the pane standard (title, one secondary line, one visible action,
// the rest in a menu), and a detail area for the selected item. It is a
// PARKING LOT the user revisits — promotion to a turn is always a user act,
// and so is keep / dismiss of an auto-captured item: capture stays un-gated,
// the bulk review names its count and asks first.
//
// What is shown, in which order, under which heading, and which action a row
// leads with are decided in `MARVINLogic/BacklogBrowse.swift` and tested
// there. This file draws the result.
//
// It adapts to the width it gets (`BacklogWindowLayout`): list and detail side
// by side with a divider, or one column in which the detail takes the place of
// the list and Back returns. The window is `PanelWindow`; this view never asks
// it for room.
//
// Keyboard: ⌘F focuses the search field, ↑↓ moves through the list, Return
// does the selected row's visible action, ⌘-click / ⇧-click select several. In
// one column → shows the detail and ⌘[ goes back. Esc (or ⌘W) closes the
// window — Esc clears the search first when it has text.

import MARVINLogic
import SwiftUI

@MainActor struct BacklogPanel: View {
    let workDir: String
    /// Parent seeds a turn from the item (model.sendControl) + flips it to `doing`.
    let onPromote: (BacklogItem) -> Void
    /// Called after any mutation so the tray chip count can refresh.
    let onChanged: () -> Void

    /// The open items, plus the resolved ones loaded so far (`BacklogPaging`).
    @State private var items: [BacklogItem] = []
    /// The Resolved tab loads closed items a page at a time when it is
    /// opened; `resolvedFetched` is how many the server has handed over.
    @State private var resolvedTotal = 0
    @State private var resolvedFetched = 0
    @State private var resolvedHasMore = false
    @State private var resolvedLoading = false
    @State private var isLoading = false
    /// The first fetch has finished (successfully or not) — until then the
    /// list shows a skeleton, never the empty state.
    @State private var hasLoaded = false
    @State private var loadError: String?
    @State private var notice: PaneNotice?
    /// Groom findings (ADR-0063), keyed to items by id. Purely an annotation
    /// layer — no code path turns a finding into a mutation.
    @State private var findings: [BacklogFinding] = []
    @State private var isGrooming = false
    @State private var groomTruncated = false
    @State private var onlyFlagged = false

    @State private var scope: BacklogScope
    @State private var query = ""
    @State private var selection: Set<String> = []
    @State private var newTitle = ""
    @State private var bulk: BacklogBulk.Kind?
    /// What the window's width allows; nil until the first pass measured it.
    @State private var arrangement: BacklogWindowLayout.Arrangement?
    @State private var browse = BacklogBrowseCache()
    /// In one column: the detail is in front of the list.
    @State private var showsDetail: Bool
    /// The list's width when the drag of the divider began, and during it.
    @State private var dragStartWidth: Double?
    @State private var liveWidth: Double?
    @FocusState private var searchFocused: Bool
    @FocusState private var listFocused: Bool

    // Sort / group / filter — persisted so the view survives a relaunch.
    @AppStorage("marvin.backlog.sort") private var sort: BacklogSort = .severity
    @AppStorage("marvin.backlog.group") private var group: BacklogGroup = .severity
    @AppStorage("marvin.backlog.showHigh") private var showHigh = true
    @AppStorage("marvin.backlog.showMed") private var showMed = true
    @AppStorage("marvin.backlog.showLow") private var showLow = true
    /// Kinds switched OFF, comma-joined (ADR-0064): empty means "show everything".
    @AppStorage("marvin.backlog.hiddenKinds") private var hiddenKindsRaw = ""
    /// Status facets switched ON (BacklogStatusFilter.swift), comma-joined: empty means "no narrowing".
    /// They replace the old Blocked picker, which is one of them now.
    @AppStorage("marvin.backlog.statuses") private var statusesRaw = ""
    @AppStorage("marvin.backlog.folded") private var foldedRaw = ""
    @AppStorage("marvin.backlog.listWidth") private var listWidth: Double = BacklogWindowLayout.usualList

    init(workDir: String, initialSelection: String? = nil,
         onPromote: @escaping (BacklogItem) -> Void,
         onChanged: @escaping () -> Void) {
        self.workDir = workDir
        self.onPromote = onPromote
        self.onChanged = onChanged
        _scope = State(initialValue: PanelRequests.shared.review ? .review : .open)
        _showsDetail = State(initialValue: initialSelection != nil)
        _selection = State(initialValue: initialSelection.map { [$0] } ?? [])
    }

    // MARK: Derived

    /// The scope counts are the project's one set of numbers (ADR-0044
    /// addendum): the same ones the chat's strip shows, so the two agree. Only
    /// before the store has heard anything do they come from the loaded list.
    private var counts: BacklogCounts {
        let store = BacklogLiveStore.shared
        return store.hasData ? store.counts.scopeCounts : BacklogBrowse.counts(items)
    }
    private var flaggedIds: Set<String> { Set(findings.map(\.id)) }
    private var hiddenKinds: Set<String> {
        Set(hiddenKindsRaw.split(separator: ",").map(String.init)).subtracting([""])
    }

    private var statuses: Set<BacklogStatusFacet> { BacklogStatusFacet.decode(statusesRaw) }

    private var filter: BacklogFilter {
        var sev: Set<String> = []
        if showHigh { sev.insert("high") }
        if showMed { sev.insert("med") }
        if showLow { sev.insert("low") }
        return BacklogFilter(scope: scope, query: query, severities: sev, hiddenKinds: hiddenKinds,
                             statuses: statuses, onlyIds: onlyFlagged ? flaggedIds : nil)
    }

    /// The item the detail shows.
    private var chosen: BacklogItem? {
        guard selection.count == 1, let id = selection.first else { return nil }
        return items.first { $0.id == id }
    }

    // MARK: Body

    var body: some View {
        let split = arrangement?.split ?? true
        let parts = toolbarParts
        let chosenList = liveWidth ?? listWidth
        let covered = !split && showsDetail && chosen != nil
        VStack(spacing: 0) {
            if covered { backBar } else { toolbar }
            if !covered {
                PaneFilterChips(chips: BacklogBrowse.chips(filter), onRemove: { apply(filter.removing($0)) }, onClearAll: clearFilters)
            }
            MarvinDivider()
            if !findings.isEmpty, !covered { groomStrip }
            if let notice {
                PaneNoticeStrip(notice: notice, onDismiss: { self.notice = nil })
                    .padding(.bottom, 4)
            }
            content(split: split, covered: covered)
        }
        // With a minimum of 0 this is the window's size and never the content's,
        // so the measurement cannot feed itself. A width that changes nothing
        // builds nothing: the frames alone follow the edge that is dragged.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .onGeometryChange(for: BacklogWindowLayout.Arrangement.self) {
            BacklogWindowLayout.Arrangement(width: $0.size.width, parts, chosenList: chosenList)
        } action: { arrangement = $0 }
        .onChange(of: selection) { _, now in
            if split || now.count != 1 { showsDetail = now.count == 1 }
        }
        .onChange(of: split) { _, now in
            if now { showsDetail = chosen != nil }
        }
        .background(MarvinTheme.panel)
        .background { shortcuts }
        // The chat's "N backlog items parked" line asks for what waits for a decision.
        .onChange(of: PanelRequests.shared.review, initial: true) { _, asked in
            guard asked else { return }
            PanelRequests.shared.review = false
            scope = .review
            showsDetail = false
            if hasLoaded { adjustInitialScope() }
        }
        .task {
            await refresh()
            adjustInitialScope()
        }
        .onChange(of: filter) { _, _ in selection.formIntersection(visibleIds) }
        // The closed items are read when their tab is opened, not when the window is.
        .onChange(of: scope) { _, next in
            if next == .resolved { Task { await loadResolved(reset: true) } }
        }
        // Another tab (or a hand edit) changed the backlog while this window is
        // open: bring the list up to date in place (ADR-0044 addendum).
        .onChange(of: BacklogLiveStore.shared.generation) { _, _ in Task { await reloadQuietly() } }
        .confirmationDialog(
            bulk.map { BacklogBulk.confirmTitle($0, bulkTargets) } ?? "",
            isPresented: Binding(get: { bulk != nil }, set: { if !$0 { bulk = nil } }),
            titleVisibility: .visible
        ) {
            if let kind = bulk {
                Button("\(kind.verb) \(bulkTargets.items.count)", role: kind == .dismiss ? .destructive : nil) {
                    let ids = bulkTargets.items.map(\.id)
                    bulk = nil
                    Task { await setStatuses(ids, kind.status) }
                }
            }
            Button("Cancel", role: .cancel) { bulk = nil }
        } message: {
            Text(bulk?.explanation ?? "")
        }
    }

    /// A hidden button carries the shortcut so it works wherever focus is.
    private var shortcuts: some View {
        Button("Search") {
            showsDetail = false
            // The field is back after this pass.
            Task { searchFocused = true }
        }
        .keyboardShortcut("f", modifiers: .command)
        .opacity(0)
        .frame(width: 0, height: 0)
        .accessibilityHidden(true)
    }

    // MARK: Toolbar

    private var toolbar: some View {
        let step = arrangement?.toolbar ?? .names
        return HStack(spacing: BacklogWindowLayout.gap) {
            scopePicker(step)
            PaneSearchField(text: $query, prompt: "Search backlog", width: nil, focus: $searchFocused)
                .frame(minWidth: BacklogWindowLayout.leastSearch, maxWidth: BacklogWindowLayout.usualSearch)
                .frame(maxWidth: .infinity, alignment: .trailing)
            switch step {
            case .names, .icons:
                let named = step == .names
                Menu { sortChoices.pickerStyle(.inline) } label: { ToolbarLabel(name: "Sort", symbol: "arrow.up.arrow.down", named: named) }
                    .menuStyle(.borderlessButton).fixedSize()
                    .help("Sort: \(sort.label)")
                    .accessibilityLabel("Sort, currently \(sort.label)")
                Menu { groupChoices } label: { ToolbarLabel(name: "Group", symbol: "square.stack.3d.up", named: named) }
                    .menuStyle(.borderlessButton).fixedSize()
                    .help("Group: \(group.label)")
                    .accessibilityLabel("Group, currently \(group.label)")
                filterMenu(named: named)
                reviewButton(named: named)
            case .more, .menu:
                filterMenu(named: false)
                moreMenu
            }
        }
        .font(MarvinFont.detail)
        .padding(.horizontal, BacklogWindowLayout.margin)
        .padding(.vertical, 6)
    }

    /// In one column, above the detail.
    private var backBar: some View {
        HStack(spacing: 0) {
            Button {
                showsDetail = false
                listFocused = true
            } label: {
                Label("Back", systemImage: "chevron.left")
                    .frame(minHeight: MarvinIcon.hitMinimum)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .foregroundStyle(MarvinTheme.accentText)
            .keyboardShortcut("[", modifiers: .command)
            .help("Back to the list (⌘[)")
            .accessibilityLabel("Back to the list")
            Spacer(minLength: 0)
        }
        .font(MarvinFont.label)
        .padding(.horizontal, BacklogWindowLayout.margin)
        .padding(.vertical, 6)
    }

    private func scopeTitle(_ s: BacklogScope) -> String {
        hasLoaded ? "\(s.title) \(counts.count(s))" : s.title
    }

    @ViewBuilder private func scopePicker(_ step: BacklogWindowLayout.Toolbar) -> some View {
        let picker = Picker("Show", selection: $scope) {
            ForEach(BacklogScope.allCases) { Text(scopeTitle($0)).tag($0) }
        }
        .labelsHidden()
        .fixedSize()
        .help("Open items, auto-captured items waiting for a decision, or resolved items")
        if step == .menu { picker.pickerStyle(.menu) } else { picker.pickerStyle(.segmented) }
    }

    private static var measured: (titles: [String], width: CGFloat) = ([], 0)

    /// The body asks at every step of a resize; the words change with the counts.
    private static func segmentsWidth(_ titles: [String]) -> CGFloat {
        if measured.titles != titles {
            measured = (titles, NSSegmentedControl(labels: titles, trackingMode: .selectOne, target: nil, action: nil).fittingSize.width)
        }
        return measured.width
    }

    /// How wide the parts are with the words they carry now.
    private var toolbarParts: BacklogWindowLayout.ToolbarParts {
        let titles = BacklogScope.allCases.map(scopeTitle)
        let active = filter.activeFilterCount > 0 ? ToolbarLabel.width("\(filter.activeFilterCount)") : 0
        let icon = ToolbarLabel.menuWidth
        let names = ["Sort", "Group", "Filter", "Review"].map(ToolbarLabel.width)
        return BacklogWindowLayout.ToolbarParts(
            scopes: Self.segmentsWidth(titles),
            scopeMenu: (titles.map(ToolbarLabel.width).max() ?? 0) + 40,
            named: [icon + names[0], icon + names[1], icon + names[2] + active, icon + names[3]],
            icons: [icon, icon, icon + active, icon],
            filterIcon: icon + active, moreIcon: icon)
    }

    private var sortChoices: some View {
        Picker("Sort by", selection: $sort) {
            ForEach(BacklogSort.allCases) { Text($0.label).tag($0) }
        }
    }

    @ViewBuilder private var groupChoices: some View {
        Picker("Group by", selection: $group) {
            ForEach(BacklogGroup.allCases) { Text($0.label).tag($0) }
        }
        .pickerStyle(.inline)
        if group != .none {
            Divider()
            Button("Fold All Groups") { foldAll(true) }
            Button("Unfold All Groups") { foldAll(false) }
        }
    }

    private func filterMenu(named: Bool) -> some View {
        Menu {
            Section("Severity") {
                Toggle("High", isOn: $showHigh)
                Toggle("Medium", isOn: $showMed)
                Toggle("Low", isOn: $showLow)
            }
            Section("Kind") {
                ForEach(BacklogBrowse.kindOrder, id: \.self) { k in
                    Toggle(BacklogBrowse.kindTitle(k), isOn: Binding(
                        get: { !hiddenKinds.contains(k) }, set: { _ in toggleKind(k) }))
                }
            }
            // Status: the facets of the scope in view, with how many each would show.
            // Choosing several shows the items that are ANY of them.
            let facets = BacklogStatusFacet.facets(in: scope)
            if !facets.isEmpty {
                let counts = browse.statusCounts(items, filter)
                Section("Status") {
                    ForEach(facets) { facet in
                        Toggle("\(facet.title)  \(counts[facet] ?? 0)", isOn: Binding(
                            get: { statuses.contains(facet) }, set: { _ in toggleStatus(facet) }))
                            .help(facet.help)
                    }
                }
            }
            if filter.activeFilterCount > 0 {
                Divider()
                Button("Clear Filters") { clearFilters() }
            }
        } label: {
            // A non-default filter shows its count, so a list that silently
            // omits rows is never mistaken for an empty backlog.
            HStack(spacing: 3) {
                ToolbarLabel(name: "Filter", symbol: filter.activeFilterCount > 0
                             ? "line.3.horizontal.decrease.circle.fill" : "line.3.horizontal.decrease.circle", named: named)
                if filter.activeFilterCount > 0 { Text("\(filter.activeFilterCount)").monospacedDigit() }
            }
        }
        .menuStyle(.borderlessButton).fixedSize()
        .help(filter.activeFilterCount > 0 ? "Filters are narrowing the list" : "Filter by status, severity or kind")
        .accessibilityLabel(filter.activeFilterCount > 0 ? "Filter, \(filter.activeFilterCount) active" : "Filter")
    }

    private static let reviewHelp =
        "Look for duplicates, stale items, unreviewed captures and references to files that no longer exist. Read-only."

    /// Review (ADR-0063) is read-only: it annotates rows with findings and
    /// changes nothing.
    private func reviewButton(named: Bool) -> some View {
        Button {
            Task { await runGroom() }
        } label: {
            if isGrooming { ProgressView().controlSize(.small).scaleEffect(0.7) }
            else { ToolbarLabel(name: "Review", symbol: "checklist", named: named) }
        }
        .buttonStyle(.borderless)
        .foregroundStyle(MarvinTheme.textPrimary)
        // The size of the menus beside it, which do not take a font.
        .font(MarvinFont.body.weight(.medium))
        .fixedSize()
        .disabled(isGrooming)
        .help(Self.reviewHelp)
        .accessibilityLabel("Review")
    }

    @ViewBuilder private var moreMenu: some View {
        if isGrooming {
            ProgressView().controlSize(.small).scaleEffect(0.7).help("Reviewing the backlog")
        } else {
            Menu {
                sortChoices
                Menu("Group by") { groupChoices }
                Divider()
                Button("Review the Backlog") { Task { await runGroom() } }.help(Self.reviewHelp)
            } label: { ToolbarLabel(name: "More", symbol: "ellipsis.circle", named: false) }
                .menuStyle(.borderlessButton).fixedSize()
                .help("Sort, group and review")
                .accessibilityLabel("Sort, group and review")
        }
    }

    /// The review's own strip: what it found, and one action to focus on it.
    private var groomStrip: some View {
        PaneNoticeStrip(
            notice: PaneNotice(
                kind: .warning,
                headline: "\(findings.count) finding\(findings.count == 1 ? "" : "s")"
                    + (groomTruncated ? " (capped — more remain)" : "")
                    + " on \(flaggedIds.count) item\(flaggedIds.count == 1 ? "" : "s") — suggestions, nothing was changed.",
                detail: onlyFlagged ? "Showing only the flagged items." : nil),
            actionTitle: onlyFlagged ? "Show All" : "Only Flagged",
            onAction: { onlyFlagged.toggle() },
            onDismiss: { findings = []; groomTruncated = false; onlyFlagged = false }
        )
        .padding(.bottom, 4)
    }

    // MARK: Content

    @ViewBuilder private func content(split: Bool, covered: Bool) -> some View {
        if !hasLoaded && items.isEmpty {
            ScrollView { SkeletonRows(count: 9, detailLines: 1).padding(14) }
                .scrollDisabled(true)
        } else if items.isEmpty, let loadError {
            PaneEmptyView(
                state: PaneEmptyState(headline: "Couldn’t load the backlog", hint: loadError, symbol: "exclamationmark.triangle"),
                actionTitle: "Retry", action: { Task { await refresh() } })
                .frame(maxHeight: .infinity)
        } else if items.isEmpty {
            // Nothing parked: the empty state and the add field, not an empty detail pane.
            listPane(opens: false)
        } else {
            columns(split: split, covered: covered)
        }
    }

    /// The list and the detail in one place each, so both keep their identity
    /// (scroll position, a text in the making) when the window goes from one
    /// column to two and back. The detail takes what is left without being told.
    private func columns(split: Bool, covered: Bool) -> some View {
        let list = arrangement?.list ?? listWidth
        return ZStack(alignment: .topLeading) {
            listPane(opens: !split)
                .frame(width: split ? list : nil)
                .opacity(covered ? 0 : 1)
                .disabled(covered)
                .accessibilityHidden(covered)
            HStack(spacing: 0) {
                if split {
                    Spacer().frame(width: list - Self.grab)
                    splitHandle(list: list)
                }
                if split || covered {
                    detailPane
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .padding(.leading, split ? -Self.grab : 0)
                }
            }
        }
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
    }

    /// The room beside the line in which it can be taken.
    private static let grab: CGFloat = 4

    /// A 1pt line with a wider grab area. The width is remembered; a double
    /// click sets the usual one.
    private func splitHandle(list: Double) -> some View {
        Rectangle()
            .fill(MarvinTheme.border)
            .frame(width: BacklogWindowLayout.divider)
            .padding(.horizontal, Self.grab)
            .contentShape(Rectangle())
            .zIndex(1)
            .columnResizePointer()
            // Measured in the window: in its own space the line runs away from
            // the pointer that moves it, and the divider trembles.
            .gesture(
                DragGesture(minimumDistance: 1, coordinateSpace: .global)
                    .onChanged { v in
                        let start = dragStartWidth ?? list
                        dragStartWidth = start
                        liveWidth = start + v.translation.width
                    }
                    .onEnded { _ in
                        // As far as it went, not as far as the pointer.
                        listWidth = arrangement?.list ?? listWidth
                        liveWidth = nil
                        dragStartWidth = nil
                    }
            )
            .simultaneousGesture(TapGesture(count: 2).onEnded { listWidth = BacklogWindowLayout.usualList })
            .help("Drag to resize, double-click for the usual width")
            .accessibilityElement()
            .accessibilityLabel("Resize the list")
            .accessibilityValue("\(Int(list)) points")
            .accessibilityAdjustableAction { direction in
                listWidth = max(BacklogWindowLayout.leastList, list + (direction == .increment ? 24 : -24))
            }
    }

    // MARK: List pane

    /// `opens`: one column, where a click on an item shows its detail.
    private func listPane(opens: Bool) -> some View {
        VStack(spacing: 0) {
            listBody(opens: opens)
            if scope == .resolved { resolvedFooter }
            if scope == .review, !bulkTargets.items.isEmpty { bulkBar }
            if scope == .open { MarvinDivider(); addRow }
        }
    }

    /// Under the Resolved list: how much of the archive is loaded, and the way to load more.
    @ViewBuilder private var resolvedFooter: some View {
        let loaded = items.filter { BacklogScope.resolved.includes(status: $0.status) }.count
        if resolvedLoading || resolvedHasMore {
            MarvinDivider()
            HStack(spacing: 8) {
                if resolvedLoading { ProgressView().controlSize(.small) }
                Text(BacklogPaging.footer(loaded: loaded, total: max(resolvedTotal, counts.resolved)) ?? "Loading…")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                Spacer(minLength: 8)
                if resolvedHasMore {
                    Button("Load More") { Task { await loadResolved(reset: false) } }
                        .disabled(resolvedLoading)
                        .accessibilityHint("Loads the next \(BacklogPaging.pageSize) resolved items")
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 6)
        }
    }

    @ViewBuilder private func listBody(opens: Bool) -> some View {
        let sections = browse.view(items, filter: filter, sort: sort, group: group)
        if sections.isEmpty {
            emptyState.frame(maxHeight: .infinity)
        } else {
            let byId = Dictionary(grouping: findings, by: \.id)
            let now = Date()
            List(selection: $selection) {
                ForEach(sections) { section in
                    let key = foldKey(section)
                    let folded = !section.title.isEmpty && BrowseDisclosure(raw: foldedRaw).isCollapsed(key)
                    if !section.title.isEmpty {
                        Button { toggleFold(key) } label: {
                            PaneSectionHeader(section.title, count: section.items.count, collapsed: folded)
                        }
                        .buttonStyle(.plain)
                        .background(alignment: .top) { if section.id == sections.first?.id { floatingBar } }
                        .listRowSeparator(.hidden)
                        .listRowInsets(EdgeInsets())
                        // A heading that is selected would empty the detail.
                        .selectionDisabled()
                        .accessibilityLabel("\(section.title), \(section.items.count) items, \(folded ? "folded" : "unfolded")")
                        .accessibilityHint("Folds or unfolds the group")
                    }
                    if !folded {
                        ForEach(section.items) { item in
                            BacklogRowView(item: item, now: now, findings: byId[item.id] ?? [],
                                           selected: selection.contains(item.id),
                                           onOpen: opens ? { click(item.id, in: sections) } : nil,
                                           onAction: { act(item, $0) })
                                .tag(item.id)
                                .background(alignment: .top) {
                                    if section.title.isEmpty, item.id == section.items.first?.id { floatingBar }
                                }
                                .listRowInsets(EdgeInsets(top: 0, leading: 8, bottom: 0, trailing: 8))
                        }
                    }
                }
            }
            .listStyle(.plain)
            .scrollContentBackground(.hidden)
            .focused($listFocused)
            .onKeyPress(.rightArrow) {
                guard opens, chosen != nil else { return .ignored }
                showsDetail = true
                return .handled
            }
            .onKeyPress(.return) {
                guard let item = chosen,
                      let primary = BacklogRowActions.forStatus(item.status).primary else { return .ignored }
                act(item, primary)
                return .handled
            }
        }
    }

    /// The bar lies over the rows, so that they and their lines reach the edge of the list.
    private var floatingBar: some View { FloatingScrollBar().frame(width: 0, height: 0) }

    /// A click on an item in one column opens it. One that adds to the selection
    /// is not a wish to read.
    private func click(_ id: String, in sections: [BacklogSection]) {
        // Only of a mouse: VoiceOver has its own keys, and an older event may still be the current one.
        let event = NSApp.currentEvent
        let keys = event?.type == .leftMouseUp || event?.type == .leftMouseDown ? event!.modifierFlags : []
        let how: BacklogSelectionClick = keys.contains(.command) ? .toggle : keys.contains(.shift) ? .extend : .replace
        let folds = BrowseDisclosure(raw: foldedRaw)
        let order = sections.filter { $0.title.isEmpty || !folds.isCollapsed(foldKey($0)) }.flatMap { $0.items.map(\.id) }
        selection = how.applied(to: selection, id, in: order)
        listFocused = true
        if how == .replace { showsDetail = true }
    }

    @ViewBuilder private var emptyState: some View {
        if filter.isNarrowed {
            // Something is hiding items; say what, and offer the way back.
            PaneEmptyView(
                state: PaneEmptyState(
                    headline: filter.isSearching ? "No results for “\(query.trimmingCharacters(in: .whitespaces))”" : "No items match the filters",
                    hint: "\(counts.count(scope)) \(scope.title.lowercased()) item\(counts.count(scope) == 1 ? " is" : "s are") hidden. Clear the search or loosen the filters.",
                    symbol: "magnifyingglass"),
                actionTitle: "Clear Search and Filters", action: { query = ""; clearFilters() })
        } else {
            switch scope {
            case .open:
                PaneEmptyView(state: PaneEmptyState(
                    headline: "Nothing parked",
                    hint: "Follow-ups MARVIN notices while it works are parked here and resurface next session. Add one below.",
                    symbol: "tray"))
            case .review:
                PaneEmptyView(state: PaneEmptyState(
                    headline: "Nothing to review",
                    hint: "Items MARVIN captures on its own wait here for a keep or a dismiss.",
                    symbol: "checkmark.circle"))
            case .resolved:
                PaneEmptyView(state: PaneEmptyState(
                    headline: "Nothing resolved yet",
                    hint: "Done and dismissed items are kept here as history.",
                    symbol: "archivebox"))
            }
        }
    }

    // MARK: Bulk review

    private var bulkTargets: BacklogBulk.Targets {
        BacklogBulk.targets(selected: selection, shown: BacklogBrowse.filter(items, filter))
    }

    /// ADR-0047 puts the bloat control at THIS pass. Both bulk acts name their
    /// count on the button and in the question, and only captures are ever in it.
    private var bulkBar: some View {
        let t = bulkTargets
        return VStack(spacing: 0) {
            MarvinDivider()
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    Text("\(t.items.count) to review")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                    Spacer(minLength: 0)
                    bulkButtons(t)
                }
                HStack(spacing: 8) { bulkButtons(t) }
                VStack(spacing: 6) { bulkButtons(t) }
            }
            .frame(maxWidth: .infinity)
            .padding(.horizontal, 10)
            .padding(.vertical, 6)
        }
    }

    @ViewBuilder private func bulkButtons(_ t: BacklogBulk.Targets) -> some View {
        Button(BacklogBulk.buttonTitle(.dismiss, t)) { bulk = .dismiss }.chip(.neutral).fixedSize()
        Button(BacklogBulk.buttonTitle(.keep, t)) { bulk = .keep }.chip(.primary).fixedSize()
    }

    private var addRow: some View {
        HStack(spacing: 8) {
            TextField("Add an item…", text: $newTitle)
                .textFieldStyle(.roundedBorder)
                .font(MarvinFont.label)
                .onSubmit { Task { await addNew() } }
            Button("Add") { Task { await addNew() } }
                .rowChip(.neutral)
                .disabled(newTitle.trimmingCharacters(in: .whitespaces).isEmpty)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 8)
    }

    // MARK: Detail pane

    @ViewBuilder private var detailPane: some View {
        if let item = chosen {
            BacklogDetailView(
                workDir: workDir, item: item,
                findings: findings.filter { $0.id == item.id },
                onPromote: onPromote,
                onChanged: { Task { await refresh(); onChanged() } },
                onDismissSheet: { selection = [] }
            )
            .id(item.id)
        } else if selection.count > 1 {
            PaneEmptyView(state: PaneEmptyState(
                headline: "\(selection.count) items selected",
                hint: scope == .review ? "Use the buttons under the list to keep or dismiss them." : "Select one item to read it.",
                symbol: "checklist"))
        } else {
            PaneEmptyView(state: PaneEmptyState(
                headline: "No item selected",
                hint: "Choose an item to read its description, notes and links.",
                symbol: "sidebar.right"))
        }
    }

    // MARK: Disclosure

    private func foldKey(_ s: BacklogSection) -> String { "\(group.rawValue):\(s.id)" }

    private func toggleFold(_ key: String) {
        var d = BrowseDisclosure(raw: foldedRaw)
        d.toggle(key)
        foldedRaw = d.raw
    }

    private func foldAll(_ fold: Bool) {
        var d = BrowseDisclosure(raw: foldedRaw)
        let sections = browse.view(items, filter: filter, sort: sort, group: group)
        for s in sections where !s.title.isEmpty {
            let key = foldKey(s)
            if d.isCollapsed(key) != fold { d.toggle(key) }
        }
        foldedRaw = d.raw
    }

    // MARK: Filter helpers

    private var visibleIds: Set<String> {
        Set(BacklogBrowse.filter(items, filter).map(\.id))
    }

    private func toggleKind(_ k: String) {
        var h = hiddenKinds
        if h.contains(k) { h.remove(k) } else { h.insert(k) }
        hiddenKindsRaw = h.sorted().joined(separator: ",")
    }

    private func toggleStatus(_ facet: BacklogStatusFacet) {
        var next = statuses
        if next.contains(facet) { next.remove(facet) } else { next.insert(facet) }
        statusesRaw = BacklogStatusFacet.encode(next)
    }

    /// Writes a filter back into the stored choices (a chip was removed, or Clear filters).
    private func apply(_ f: BacklogFilter) {
        (showHigh, showMed, showLow) = (f.severities.contains("high"), f.severities.contains("med"), f.severities.contains("low"))
        hiddenKindsRaw = f.hiddenKinds.sorted().joined(separator: ",")
        statusesRaw = BacklogStatusFacet.encode(f.statuses)
        onlyFlagged = f.onlyIds != nil
    }

    private func clearFilters() { apply(filter.cleared()) }

    /// Opened on Open with nothing in it but captures waiting: land where the work is.
    private func adjustInitialScope() {
        let c = counts
        if scope == .open, c.open == 0, c.review > 0 { scope = .review }
        if scope == .review, c.review == 0 { scope = .open }
    }

    // MARK: Actions

    private func post(_ n: PaneNotice) {
        notice = n
        if case .auto(let seconds) = n.dismissal {
            Task {
                try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
                if notice == n { notice = nil }
            }
        }
    }

    private func act(_ item: BacklogItem, _ action: BacklogAction) {
        switch action {
        case .plan:
            onPromote(item)
        case .export:
            Task { await exportIssue(item) }
        default:
            if let status = action.targetStatus { Task { await setStatus(item, status) } }
        }
    }

    private func refresh() async {
        isLoading = true
        defer { isLoading = false; hasLoaded = true }
        do {
            // The open items only; the archive comes by page when its tab is opened.
            items = BacklogPaging.mergeOpen(try await BacklogService.shared.fetch(workDir: workDir), into: items)
            loadError = nil
        } catch {
            loadError = ErrorText.plain(error)
            if !items.isEmpty { post(PaneNotice(kind: .error, headline: "Couldn’t refresh the backlog.", detail: ErrorText.plain(error))) }
        }
    }

    /// Re-read the list after the backlog changed somewhere else. No skeleton,
    /// no notice on failure, and nothing is assigned when nothing differs — the
    /// window must not blink for a change it already shows.
    private func reloadQuietly() async {
        guard hasLoaded, !isLoading, let fresh = try? await BacklogService.shared.fetch(workDir: workDir) else { return }
        let merged = BacklogPaging.mergeOpen(fresh, into: items)
        if merged != items { items = merged }
    }

    /// The Resolved tab: the first page when it is opened (`reset`), the next one on "Load more".
    private func loadResolved(reset: Bool) async {
        guard !resolvedLoading else { return }
        resolvedLoading = true
        defer { resolvedLoading = false }
        let offset = reset ? 0 : resolvedFetched
        do {
            let page = try await BacklogService.shared.fetchResolved(workDir: workDir, offset: offset)
            items = BacklogPaging.mergePage(page.items, into: items, reset: reset)
            resolvedFetched = offset + page.items.count
            resolvedTotal = page.total
            resolvedHasMore = page.hasMore
        } catch {
            post(PaneNotice(kind: .error, headline: "Couldn’t load the resolved items.", detail: ErrorText.plain(error)))
        }
    }

    /// Done / Dismiss / Keep / Reopen: change the row where it is, then tell the
    /// server — a refetch of the whole list after every click made the window
    /// "barely move" (2026-09-30). On failure the row is put back.
    private func setStatus(_ item: BacklogItem, _ status: String) async {
        guard let idx = items.firstIndex(where: { $0.id == item.id }) else { return }
        let previous = items[idx].status
        items[idx].status = status
        selection.remove(item.id)
        do {
            try await BacklogService.shared.setStatus(workDir: workDir, id: item.id, status: status)
            onChanged()
        } catch {
            if let i = items.firstIndex(where: { $0.id == item.id }) { items[i].status = previous }
            post(PaneNotice(kind: .error, headline: "Couldn’t update “\(item.title)”.", detail: ErrorText.plain(error)))
        }
    }

    /// The bulk review. Only reached through the confirm that named the count.
    private func setStatuses(_ ids: [String], _ status: String) async {
        var failed = 0
        for id in ids {
            guard let idx = items.firstIndex(where: { $0.id == id }) else { continue }
            let previous = items[idx].status
            items[idx].status = status
            do {
                try await BacklogService.shared.setStatus(workDir: workDir, id: id, status: status)
            } catch {
                failed += 1
                if let i = items.firstIndex(where: { $0.id == id }) { items[i].status = previous }
            }
        }
        selection = []
        onChanged()
        if failed > 0 {
            post(PaneNotice(kind: .warning, headline: "\(ids.count - failed) of \(ids.count) updated; \(failed) failed.", detail: nil))
        } else {
            post(PaneNotice(kind: .success, headline: "\(ids.count) item\(ids.count == 1 ? "" : "s") \(status == "open" ? "kept" : "dismissed")."))
        }
    }

    /// Review the backlog (ADR-0063). Annotates rows; changes nothing.
    private func runGroom() async {
        isGrooming = true
        defer { isGrooming = false }
        do {
            let result = try await BacklogService.shared.groom(workDir: workDir)
            findings = result.findings
            groomTruncated = result.truncated
            onlyFlagged = !result.findings.isEmpty
            if result.findings.isEmpty {
                // An empty annotation layer is indistinguishable from "the
                // button didn't work", so say so.
                post(PaneNotice(kind: .info, headline: "Reviewed — nothing stale, duplicated or unreviewed."))
            }
        } catch {
            post(PaneNotice(kind: .error, headline: "The review failed.", detail: ErrorText.plain(error)))
        }
    }

    private func addNew() async {
        let title = newTitle.trimmingCharacters(in: .whitespaces)
        guard !title.isEmpty else { return }
        newTitle = ""
        do {
            let related = try await BacklogService.shared.add(workDir: workDir, title: title, body: nil, severity: nil)
            await refresh()
            onChanged()
            // The item IS added — a possible duplicate is a hint, not a
            // rejection (ADR-0044 addendum). Nothing is touched for the user.
            if !related.isEmpty {
                let titles = related.map { "“\($0.title)”" }.joined(separator: ", ")
                post(PaneNotice(kind: .warning, headline: related.count == 1
                    ? "Added. This looks like the same work as \(titles) — merge or resolve one?"
                    : "Added. This looks like the same work as \(related.count) existing items: \(titles)."))
            }
        } catch {
            post(PaneNotice(kind: .error, headline: "Couldn’t add the item.", detail: ErrorText.plain(error)))
        }
    }

    private func exportIssue(_ item: BacklogItem) async {
        do {
            let url = try await BacklogService.shared.promoteIssue(workDir: workDir, id: item.id)
            post(PaneNotice(kind: .success, headline: "Filed as an issue.", detail: url))
            await refresh()
            onChanged()
        } catch {
            post(PaneNotice(kind: .error, headline: "Export failed.", detail: ErrorText.plain(error)))
        }
    }
}

/// An action of the toolbar: an icon, with its name where there is room.
@MainActor private struct ToolbarLabel: View {
    let name: String
    let symbol: String
    let named: Bool

    var body: some View {
        if named {
            Label(name, systemImage: symbol).labelStyle(.titleAndIcon)
        } else {
            Label(name, systemImage: symbol).labelStyle(.iconOnly)
        }
    }

    /// An icon with the arrow of its menu.
    static let menuWidth: Double = 34

    static func width(_ text: String) -> Double {
        (text as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: NSFont.systemFontSize)]).width + 5
    }
}

private extension View {
    /// The pointer that says "this line can be dragged".
    @ViewBuilder func columnResizePointer() -> some View {
        if #available(macOS 15, *) {
            pointerStyle(.columnResize)
        } else {
            onHover { inside in
                if inside { NSCursor.resizeLeftRight.push() } else { NSCursor.pop() }
            }
        }
    }
}
