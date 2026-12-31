// PaneLibrary — one layout for the screens that manage installed things
// (Skills, Plugins).
//
//   wide (640 pt and more)                      narrow
//   SKILLS 46        [Add…] […] │ name          SKILLS 46   [Add…] […]
//   [Installed|Updates 8|…]     │ what it is    [Installed|Updates 8|…]
//   [ filter ]                  │ on/off        [ filter ]
//   ⚠ name            ⬤        │ actions       ⚠ name             ⬤
//     one line                  │ facts           one line
//
//   - Three tabs, one question each: what is installed, what has a newer
//     version, what else could I add. `LibraryPlan` (MARVINLogic, tested) sorts,
//     filters and counts; this file draws.
//   - A row is quiet: a mark only when something needs a person, a name, one line,
//     and the switch at the right edge. Its verbs are in the detail, in the "…"
//     that shows under the pointer, in the context menu and in VoiceOver's
//     actions, always the same list.
//   - The detail sits beside the list where there is room and takes its place
//     where there is not. Neither gets wider than a person can read.
//
// The two panes supply data and words and nothing else. A difference between them
// that is not a word belongs here, as a case both could use.
//
// Width comes from one root `GeometryReader`, not a measured state: it reads the
// size it was given and writes nothing, so it cannot feed back into layout
// (ADR-0062), and it asks its pane for no width of its own (ADR-0114).

import MARVINLogic
import SwiftUI

// MARK: - What a pane supplies

/// The words one library differs by.
struct PaneLibraryWords {
    /// "Skills", in the header.
    let title: String
    let symbol: String
    /// "skill", for sentences.
    let one: String
    var many: String { one + "s" }
    /// The third tab: "Browse", "Suggested".
    let browse: String
    let addHelp: String
    /// What one is, for the overview: "A skill is a set of instructions …"
    let about: String
    /// After the number of offers: "suggested for this project".
    let offered: String
    /// The overview beside the third tab: what choosing something there does.
    let browseAbout: [String]
    /// Under "no skills yet".
    let nothingYet: String
    /// Browse with nothing to offer.
    let browseEmpty: (headline: String, hint: String)
    /// Updates when no entry has a recorded source.
    let nothingToCheck: String
    /// What a group is, as its title's tooltip, by section key.
    var groupHelp: [String: String] = [:]
}

/// One line of a detail's table.
struct PaneLibraryFact: Identifiable {
    let label: String
    let value: String
    var mono = false
    /// A caution, with its glyph.
    var caution = false
    var id: String { label }
}

struct PaneLibraryItem: Identifiable {
    let entry: LibraryEntry
    /// A name that is an identifier draws monospaced; "Review the skills" does not.
    var nameIsIdentifier = true
    /// Published by Anthropic: a seal and the word.
    var isAnthropic = false
    /// A word at the right edge of a row that has no switch ("Project").
    var tag: String? = nil
    var tagHelp: String? = nil
    /// Browse: the main verb in one or two words, on the row under the pointer and
    /// on the selected one. Return presses it there.
    var rowVerb: String? = nil
    /// Second line of the row in Updates: what it moves from and to.
    var updateLine: String? = nil
    /// The same as a sentence, in the detail.
    var updateSentence: String? = nil
    /// Its version as the engine lists it, for the button over what waits.
    var row: LibraryRow? = nil
    /// Where it seems to come from, while no source is recorded.
    var proposalLine: String? = nil
    var busy = false
    var onToggle: ((Bool) -> Void)? = nil
    /// Under the switch in the detail, or in its place when there is none.
    var switchNote: String? = nil
    /// "Example Org · example-marketplace · version 1.4.0"
    var kind: String = ""
    /// What to do about `entry.issue` or a failed update.
    var remedy: String? = nil
    /// Prose under the description: why it is suggested.
    var notes: [String] = []
    /// Under the buttons: what the main one does.
    var actionNote: String? = nil
    /// "What it loads", for entries that load several kinds of thing.
    var loads: [PaneLibraryFact] = []
    var facts: [PaneLibraryFact] = []
    /// Every verb, the main one first. The first `.primary` is the detail's button.
    var actions: [PaneRowItem] = []

    var id: String { entry.id }
}

/// The line and the action under a Browse group's title.
struct PaneLibraryGroupExtra {
    var note: String? = nil
    var actionTitle: String? = nil
    var actionHelp: String? = nil
    var busyLabel: String? = nil
    var action: () -> Void = {}
}

struct PaneLibraryModel {
    enum Phase: Equatable { case noProject, loading(String), failed, ready }
    var phase: Phase
    var items: [PaneLibraryItem] = []
    var offers: [LibraryGroup] = []
    /// How many of the third tab's entries a person could add.
    var offered = 0
    var extras: [String: PaneLibraryGroupExtra] = [:]
    /// How many installed entries have a source to check.
    var checkable = 0
    var checkedAt: Date? = nil
    var checking = false
    /// MARVIN looks for new versions by itself once a day.
    var looks = true
    /// "Update all" is at entry `done` of `total`.
    var bulk: (done: Int, total: Int)? = nil
    /// The last refresh failed, so the list shows what was read before it.
    var isStale = false
    var notice: PaneNotice? = nil

    var onAdd: () -> Void = {}
    var onRefresh: () -> Void = {}
    var onCheck: () -> Void = {}
    var onUpdateAll: ([String]) -> Void = { _ in }
    /// Open the review of these entries.
    var onReview: ([String]) -> Void = { _ in }
    /// Look in a repository for what has no source; nil where nothing needs one.
    var onCompare: (() -> Void)? = nil
    var onDismissNotice: () -> Void = {}
}

// MARK: - The layout

@MainActor struct PaneLibrary: View {
    let words: PaneLibraryWords
    let model: PaneLibraryModel
    @Binding var place: LibraryPlace
    let groups: PaneCollapseStore

    /// Hands the keyboard to the list, or to an opened detail.
    @State private var listFocus = 0
    @FocusState private var detailFocused: Bool

    private var entries: [LibraryEntry] { model.items.map(\.entry) }
    private var installedCount: Int { model.items.filter { $0.entry.isInstalled }.count }

#if MARVIN_RUST
    init(words: PaneLibraryWords, model: PaneLibraryModel, place: Binding<LibraryPlace>, groups: PaneCollapseStore) {
        self.words = words
        self.model = model.sharedReadOnly()
        _place = place
        self.groups = groups
    }
#endif

    var body: some View {
        // Whole-pane states have no list, so they have no columns either.
        if model.phase != .ready {
            wholePane
        } else {
            GeometryReader { geo in
                columns(LibraryLayout.listWidth(in: geo.size.width).map { CGFloat($0) }, width: geo.size.width)
            }
        }
    }

    @ViewBuilder private var wholePane: some View {
        VStack(spacing: 0) {
            PaneHeader(title: words.title, symbol: words.symbol)
#if MARVIN_RUST
            SharedSettingsNote()
#endif
            switch model.phase {
            case .noProject:
                PaneEmptyView(state: .noProject(words.many)).frame(maxHeight: .infinity)
            case .loading(let label):
                PaneLoadingView(label: label)
                Spacer(minLength: 0)
            case .failed, .ready:
                PaneEmptyView(
                    state: .couldNotLoad(words.many, reason: "Check that MARVIN's server is running, then try again."),
                    actionTitle: "Retry", action: model.onRefresh
                ).frame(maxHeight: .infinity)
            }
            noticeStrip
        }
        .background(MarvinTheme.background)
    }

    /// The list stays mounted under an opened narrow detail: Back finds it where
    /// it was, scrolled and selected.
    private func columns(_ listWidth: CGFloat?, width: CGFloat) -> some View {
        let sections = LibraryPlan.sections(place.tab, entries, offers: model.offers, filter: place.filter)
        let shown = place.shown(in: sections.flatMap(\.ids), split: listWidth != nil)
        let item = shown.flatMap { id in model.items.first { $0.id == id } }
        let covered = listWidth == nil && item != nil
        return HStack(spacing: 0) {
            ZStack(alignment: .topLeading) {
                listColumn(sections, split: listWidth != nil)
                    .opacity(covered ? 0 : 1)
                    .allowsHitTesting(!covered)
                    .accessibilityHidden(covered)
                if covered, let item { narrowDetail(item) }
            }
            // Leading: a header wider than a very narrow sidebar is cut on the right only.
            .frame(width: listWidth ?? width, alignment: .leading)
            .background(MarvinTheme.background)
            if listWidth != nil {
                MarvinDivider()
                Group {
                    if let item {
                        detail(item, accent: place.tab != .updates)
                    } else {
                        overview
                    }
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                .background(MarvinTheme.panel)
            }
        }
    }

    // MARK: List column

    private func listColumn(_ sections: [LibrarySection], split: Bool) -> some View {
        let filtering = PaneFilter.isActive(place.filter)
        let visible = sections.filter { isOpen($0, filtering) }.flatMap(\.ids)
        let byId = Dictionary(model.items.map { ($0.id, $0) }, uniquingKeysWith: { a, _ in a })
        return VStack(spacing: 0) {
            header
#if MARVIN_RUST
            SharedSettingsNote()
#endif
            tabPicker
            PaneFilterField(text: $place.filter, prompt: "Filter \(words.many)", onDown: {
                if place.selection == nil { place.selection = visible.first }
                listFocus += 1
            })
            .padding(.bottom, PaneSpace.tight)
            if model.isStale {
                PaneNoticeStrip(
                    notice: PaneNotice(kind: .warning, headline: "MARVIN's server did not answer.",
                                       detail: "This list is from before. Switches and updates will not work until it is back."),
                    onAction: model.onRefresh)
            }
            if sections.isEmpty {
                emptyTab(filtering: filtering)
            } else {
                PaneScrollList(
                    rows: visible.compactMap { id in byId[id].map { (id: id, title: $0.entry.name) } },
                    selection: $place.selection, focusRequest: listFocus,
                    onActivate: { id in activate(byId[id], split: split) },
                    onSpace: { id in
                        guard place.tab == .installed, let item = byId[id] else { return }
                        item.onToggle?(!isOn(item))
                    },
                    onEscape: {
                        if place.detailOpen { place.back(); return true }
                        if filtering { place.filter = ""; return true }
                        return false
                    }
                ) {
                    ForEach(sections, id: \.key) { section in
                        sectionHeader(section, filtering: filtering)
                        if isOpen(section, filtering) {
                            // No `.id` on the row itself: the lazy stack then kept the
                            // old group's row for one that changed group, and never
                            // updated it. `scrollTo` finds a row by this id.
                            ForEach(section.ids, id: \.self) { id in
                                if let item = byId[id] {
                                    PaneLibraryRow(item: item, tab: place.tab, selected: place.selection == id,
                                                   onOpen: { open(id) })
                                }
                            }
                        }
                    }
                    footer(filtering: filtering)
                }
                // Each tab is its own list: it opens at its top, or at its selected row.
                .id(place.tab)
            }
            noticeStrip
        }
    }

    private func isOpen(_ s: LibrarySection, _ filtering: Bool) -> Bool {
        PaneCollapseState.isShown(collapsed: groups.isCollapsed(s.key, default: s.startsCollapsed), filterActive: filtering)
    }

    private func isOn(_ item: PaneLibraryItem) -> Bool { item.entry.place == .installed(on: true) }

    private func open(_ id: String) {
        MarvinMotion.with(MarvinTheme.transition, kind: .fade) { place.open(id) }
    }

    private func back() {
        MarvinMotion.with(MarvinTheme.transition, kind: .fade) { place.back() }
        listFocus += 1
    }

    /// Return opens a row; where its main button is on screen already, in the detail
    /// beside the list, Return presses it, the way it presses a dialog's.
    private func activate(_ item: PaneLibraryItem?, split: Bool) {
        guard let item else { return }
        if !split && !place.detailOpen { open(item.id) } else { primary(item)?.perform() }
    }

    private func primary(_ item: PaneLibraryItem) -> PaneRowItem? {
        item.busy ? nil : item.actions.first { $0.role == .primary && $0.enabled }
    }

    private var header: some View {
        PaneHeader(title: words.title, symbol: words.symbol, count: installedCount) {
#if MARVIN_RUST
            PaneActionButton(title: "Add…", help: words.addHelp, action: model.onAdd)
                .disabled(true)
#else
            PaneActionButton(title: "Add…", help: words.addHelp, action: model.onAdd)
#endif
            PaneOverflowMenu(label: "More actions for \(words.many)") {
                Button("Check for Updates", action: check)
                    .disabled(model.checking || model.bulk != nil || installedCount == 0)
                if let onCompare = model.onCompare {
                    Button("Compare with a Repository…", action: onCompare)
                        .help("Name a repository, and MARVIN proposes it as the source of the \(words.many) it holds.")
                }
                Button("Refresh", action: model.onRefresh)
                    .help("Read the installed \(words.many) from disk again. It does not look upstream.")
            }
        }
    }

    private func check() {
        place.go(to: .updates)
        model.onCheck()
    }

    private var tabPicker: some View {
        let waiting = LibraryPlan.waitingCount(entries)
        let picker = Picker("View", selection: Binding(get: { place.tab }, set: { place.go(to: $0) })) {
            ForEach(LibraryTab.allCases, id: \.self) { tab in
                Text(LibraryPlan.tabTitle(tab, browse: words.browse, waiting: waiting)).tag(tab)
            }
        }
        // A segmented control does not shrink: in a sidebar narrower than its
        // labels it made the whole column wider than the pane, which then cut
        // every row on both sides. There it is a menu instead.
        return ViewThatFits(in: .horizontal) {
            picker.pickerStyle(.segmented)
            picker.pickerStyle(.menu)
        }
        .labelsHidden()
        .controlSize(.small)
        .frame(maxWidth: .infinity)
        .padding(.horizontal, PaneSpace.gutter)
        .padding(.bottom, PaneSpace.standard)
    }

    @ViewBuilder
    private func sectionHeader(_ s: LibrarySection, filtering: Bool) -> some View {
        let extra = model.extras[s.key]
        PaneSectionHeader(
            title: title(s), count: s.ids.count, tint: s.key == "attention" || s.key == "failed" ? MarvinTheme.danger : MarvinTheme.textMuted,
            collapsed: isOpen(s, filtering) ? false : true,
            onToggle: filtering ? nil : { groups.toggle(s.key, default: s.startsCollapsed) },
            help: words.groupHelp[s.key],
            trailing: {
                if s.key == "waiting" {
                    updateAll(s.ids, filtering: filtering)
                } else if let busy = extra?.busyLabel {
                    ProgressView().controlSize(.small).scaleEffect(0.7).accessibilityLabel(busy)
                } else if let extra, let title = extra.actionTitle {
                    PaneActionButton(title: title, help: extra.actionHelp, action: extra.action)
                }
            })
        if let note = extra?.note ?? (s.key == "waiting" ? LibraryReview.why(waiting(s.ids)) : nil), isOpen(s, filtering) { PaneNote(text: note) }
    }

    private func title(_ s: LibrarySection) -> String {
        guard s.key == "waiting", let bulk = model.bulk else { return s.title }
        return "Updating \(min(bulk.done + 1, bulk.total)) of \(bulk.total)…"
    }

    /// The rows behind these entries that have a version to wait for.
    private func waiting(_ ids: [String]) -> [LibraryRow] { model.items.filter { ids.contains($0.id) }.compactMap(\.row) }

    /// The tab's one accent button. It is about the rows below it, so while a
    /// filter is on it says how many those are.
    @ViewBuilder
    private func updateAll(_ ids: [String], filtering: Bool) -> some View {
        if model.bulk != nil {
            ProgressView().controlSize(.small).scaleEffect(0.7).accessibilityLabel("Updating")
        } else {
            let button = LibraryReview.button(waiting(ids), filtering: filtering)
            PaneActionButton(
                title: button.title, role: .filled,
                help: button.reviews ? "See what is new in each, and choose what to install."
                    : "Install the newest version of each \(words.one) in this group, one after another.",
                disabled: model.checking || model.items.contains(where: \.busy)
            ) { button.reviews ? model.onReview(ids) : model.onUpdateAll(ids) }
        }
    }

    @ViewBuilder
    private func footer(filtering: Bool) -> some View {
        elsewhere
        if place.tab == .updates, !filtering { checkedLine.padding(.horizontal, PaneSpace.gutter).padding(.top, PaneSpace.section) }
    }

    /// The filter looks at one tab; this is how a match in the other one is found.
    @ViewBuilder private var elsewhere: some View {
        ForEach(LibraryPlan.matchesElsewhere(place.tab, entries, filter: place.filter), id: \.tab) { hit in
            let name = LibraryPlan.tabTitle(hit.tab, browse: words.browse, waiting: 0)
            Button("Show \(hit.count) in \(name)") { place.go(to: hit.tab) }
                .rowChip(.neutral)
                .padding(.horizontal, PaneSpace.gutter)
                .padding(.top, PaneSpace.section)
        }
    }

    private var checkedLine: some View {
        HStack(spacing: PaneSpace.standard) {
            if model.checking {
                ProgressView().controlSize(.small).scaleEffect(0.7)
                Text("Looking for new versions…")
            } else {
                if let at = model.checkedAt { Text("Checked \(Self.when(at))") }
                Button(model.checkedAt == nil ? "Check for Updates" : "Check Again", action: check)
                    .rowChip(.neutral)
                    .disabled(model.bulk != nil)
            }
        }
        .font(PaneFont.hint)
        .foregroundStyle(MarvinTheme.textMuted)
    }

    /// "at 14:32", or "on 2 Oct 2026" when that was another day.
    private static func when(_ at: Date) -> String {
        Calendar.current.isDateInToday(at) ? "at \(at.formatted(date: .omitted, time: .shortened))" : "on \(at.formatted(date: .abbreviated, time: .omitted))"
    }

    // MARK: Empty tabs

    @ViewBuilder
    private func emptyTab(filtering: Bool) -> some View {
        VStack(spacing: 0) {
            if filtering {
                PaneEmptyView(state: .filtered(query: place.filter, noun: words.many), actionTitle: "Clear Filter") { place.filter = "" }
                elsewhere
            } else if place.tab == .updates {
                if model.checking {
                    checkedLine.padding(.vertical, PaneSpace.roomy)
                } else {
                    updatesIdle
                }
            } else if place.tab == .browse {
                PaneEmptyView(state: PaneEmptyState(headline: words.browseEmpty.headline, hint: words.browseEmpty.hint, symbol: words.symbol))
            } else {
#if MARVIN_RUST
                PaneEmptyView(state: .nothingYet(words.many, hint: words.nothingYet))
#else
                PaneEmptyView(state: .nothingYet(words.many, hint: words.nothingYet), actionTitle: "Add…", action: model.onAdd)
#endif
            }
            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }

    @ViewBuilder private var updatesIdle: some View {
        switch LibraryPlan.updatesIdle(installed: installedCount, checkable: model.checkable, checked: model.checkedAt != nil) {
        case .nothingInstalled:
            PaneEmptyView(state: .nothingYet(words.many, hint: words.nothingYet))
        case .nothingToCheck:
#if MARVIN_RUST
            PaneEmptyView(state: PaneEmptyState(headline: "Nothing to check", hint: RustApp.sharedSettings, symbol: "link"))
#else
            PaneEmptyView(state: PaneEmptyState(headline: "Nothing to check", hint: words.nothingToCheck, symbol: "link"))
#endif
        case .notChecked(let n):
            PaneEmptyView(
                state: PaneEmptyState(headline: "Not checked yet",
                                      hint: "MARVIN can look for a newer version of \(n) \(n == 1 ? words.one : words.many). A check installs nothing.",
                                      symbol: "arrow.triangle.2.circlepath"),
                actionTitle: "Check for Updates", action: check)
        case .upToDate(let n):
            PaneEmptyView(
                state: PaneEmptyState(headline: "Everything is up to date",
                                      hint: "\(n) \(n == 1 ? words.one : words.many) checked\(model.checkedAt.map { " " + Self.when($0) } ?? "").",
                                      symbol: "checkmark.circle"),
                actionTitle: "Check Again", action: check)
        }
    }

    @ViewBuilder private var noticeStrip: some View {
        if let notice = model.notice {
            PaneNoticeStrip(notice: notice, onDismiss: model.onDismissNotice).padding(.bottom, PaneSpace.standard)
        }
    }

    // MARK: Detail

    private func detail(_ item: PaneLibraryItem, accent: Bool) -> some View {
        PaneLibraryDetail(item: item, accent: accent)
            // A new entry starts at its top.
            .id(item.id)
    }

    /// Beside the list while no row is selected. It answers its tab's question, and
    /// each line leads to the rows it counts.
    private var overview: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                switch place.tab {
                case .installed: installedOverview
                case .updates: updatesOverview
                case .browse: browseOverview
                }
            }
            .padding(.horizontal, MarvinSpace.xl)
            .padding(.vertical, MarvinSpace.l)
            .frame(maxWidth: CGFloat(LibraryLayout.detailMaximum), alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func count(_ n: Int) -> String { "\(n) \(n == 1 ? words.one : words.many)" }

    private func overviewText(_ title: String, _ about: [String]) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Text(title).font(MarvinFont.title).foregroundStyle(MarvinTheme.textPrimary).accessibilityAddTraits(.isHeader)
            ForEach(about, id: \.self) { Text($0).font(MarvinFont.body).lineSpacing(3).foregroundStyle(MarvinTheme.textPrimary) }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    /// The glyphs, not the hover fills, line up with the text above.
    private func overviewLines(@ViewBuilder _ lines: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xxs, content: lines).padding(.horizontal, -PaneSpace.compact)
    }

    @ViewBuilder private var installedOverview: some View {
        let o = LibraryOverview(entries)
        overviewText(o.installed == 0 ? "No \(words.many) yet" : "\(count(o.installed)) installed", [words.about])
        overviewLines {
            if let first = o.firstAttention {
                overviewLine(LibraryMark.notLoaded.symbol, LibraryMark.notLoaded.tint,
                             o.attention == 1 ? "1 needs attention" : "\(o.attention) need attention") { place.reveal(first, in: .installed) }
            }
            if o.on > 0 {
                overviewLine("checkmark.circle", MarvinTheme.textMuted, "\(o.on) on in this project") { show("enabled", in: .installed) }
            }
            if o.off > 0 {
                overviewLine("circle", MarvinTheme.textMuted, "\(o.off) off in this project") { show("available", in: .installed) }
            }
            if o.waiting > 0 {
                overviewLine(LibraryMark.updateWaiting.symbol, LibraryMark.updateWaiting.tint,
                             o.waiting == 1 ? "1 update available" : "\(o.waiting) updates available") { place.go(to: .updates) }
            } else if o.installed > 0 {
                overviewLine("arrow.triangle.2.circlepath", MarvinTheme.textMuted,
                             model.checkedAt == nil ? "Updates not checked yet" : "No updates waiting") { place.go(to: .updates) }
            }
            if model.offered > 0 {
                overviewLine(words.symbol, MarvinTheme.textMuted, "\(model.offered) \(words.offered)") { place.go(to: .browse) }
            }
#if !MARVIN_RUST
            overviewLine("plus.circle", MarvinTheme.textMuted, words.addHelp, action: model.onAdd)
#endif
        }
    }

    @ViewBuilder private var updatesOverview: some View {
#if MARVIN_RUST
        overviewText("Updates", [RustApp.sharedSettings])
#else
        let waiting = LibraryPlan.waitingCount(entries)
        let without = installedCount - model.checkable
        overviewText(waiting == 1 ? "1 update available" : waiting > 0 ? "\(waiting) updates available" : "Updates", [
            "MARVIN shows what a new version changes before it replaces the installed copy, and keeps the copy it replaced.",
            model.looks ? "It looks once a day at the addresses your \(words.many) came from. A look installs nothing."
                : "It looks for new versions only when you ask. Settings has a switch for a daily look.",
        ])
        if without > 0 {
            Text("\(count(without)) \(without == 1 ? "has" : "have") no recorded address, so MARVIN cannot check \(without == 1 ? "it" : "them").")
                .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
        }
#endif
    }

    @ViewBuilder private var browseOverview: some View {
        overviewText("\(count(model.offered)) you could add", words.browseAbout)
        if model.items.contains(where: { !$0.entry.isInstalled && $0.isAnthropic }) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                PaneAnthropicMark(short: false)
                Text("marks what Anthropic published. Everything else comes from its own authors.")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
            }
        }
        overviewLines {
            ForEach(LibraryPlan.sections(.browse, entries, offers: model.offers).filter { !$0.ids.isEmpty }, id: \.key) { s in
                overviewLine(words.symbol, MarvinTheme.textMuted, "\(s.title): \(s.ids.count)") { show(s.key, in: .browse) }
            }
#if !MARVIN_RUST
            overviewLine("plus.circle", MarvinTheme.textMuted, words.addHelp, action: model.onAdd)
#endif
        }
    }

    private func overviewLine(_ symbol: String, _ tint: Color, _ text: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: MarvinSpace.m) {
                Image(systemName: symbol).font(.system(size: MarvinIcon.regular)).foregroundStyle(tint).frame(width: 18)
                    .accessibilityHidden(true)
                Text(text)
            }
            .padding(.vertical, MarvinSpace.xxs)
        }
        .buttonStyle(PaneQuietButtonStyle())
    }

    /// Go to a group, closed or not, at its first row.
    private func show(_ key: String, in tab: LibraryTab) {
        place.filter = ""
        place.go(to: tab)
        guard let s = LibraryPlan.sections(tab, entries, offers: model.offers).first(where: { $0.key == key }) else { return }
        if groups.isCollapsed(key, default: s.startsCollapsed) { groups.toggle(key, default: s.startsCollapsed) }
        place.selection = s.ids.first
        listFocus += 1
    }

    private func narrowDetail(_ item: PaneLibraryItem) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Button(action: back) {
                HStack(spacing: PaneSpace.tight) {
                    Image(systemName: "chevron.left").font(.system(size: MarvinIcon.small, weight: .semibold))
                    Text(LibraryPlan.tabTitle(place.tab, browse: words.browse, waiting: 0))
                }
                .padding(.trailing, PaneSpace.tight)
            }
            .buttonStyle(PaneQuietButtonStyle())
            .help("Back to the list (Esc)")
            .accessibilityLabel("Back to \(LibraryPlan.tabTitle(place.tab, browse: words.browse, waiting: 0))")
            .padding(.horizontal, PaneSpace.tight)
            .frame(height: MarvinTheme.paneHeaderHeight)
            MarvinDivider()
            detail(item, accent: true)
                .focusable()
                .focusEffectDisabled()
                .focused($detailFocused)
                // On the next turn, or the list, which takes focus when the
                // selection changes, would win.
                .onAppear { Task { detailFocused = true } }
            noticeStrip
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(MarvinTheme.panel)
        .onKeyPress(.escape) { back(); return .handled }
        .onKeyPress(.return) {
            guard detailFocused, let go = primary(item) else { return .ignored }
            go.perform()
            return .handled
        }
        .transition(.opacity)
    }
}

// MARK: - Row

@MainActor struct PaneLibraryRow: View {
    let item: PaneLibraryItem
    let tab: LibraryTab
    let selected: Bool
    let onOpen: () -> Void

    @State private var hovering = false

    private var entry: LibraryEntry { item.entry }
    /// In Updates every row waits, so the mark would say nothing there.
    private var mark: LibraryMark? {
        let m = LibraryMark.of(entry)
        return tab == .updates && m == .updateWaiting ? nil : m
    }

    /// Only a problem gets a second line of text; its whole story is in the detail.
    private var isProblem: Bool {
        mark == .notLoaded || mark == .updateFailed || (tab == .updates && entry.failure != nil)
    }

    /// The line under the name: what is wrong, what it moves to, or what it is.
    private var line: (text: String, tint: Color)? {
        if tab == .updates {
            if let why = entry.failure { return (why, MarvinTheme.danger) }
            if let why = entry.silence { return (why, MarvinTheme.textMuted) }
            if entry.isGone { return ("Your copy keeps working.", MarvinTheme.textMuted) }
            if entry.proposed { return item.proposalLine.map { ($0, MarvinTheme.textMuted) } }
            if entry.update != .done { return item.updateLine.map { ($0, MarvinTheme.textMuted) } }
        }
        switch mark {
        case .notLoaded?: return ("Not loaded. \(entry.issue?.cause ?? "")", MarvinTheme.danger)
        case .updateFailed?: return ("Update failed. \(entry.failure ?? "")", MarvinTheme.danger)
        default: return entry.summary.isEmpty ? nil : (entry.summary, MarvinTheme.textMuted)
        }
    }

    var body: some View {
        HStack(spacing: PaneSpace.standard) {
            HStack(spacing: PaneSpace.tight) {
                Group {
                    if let mark {
                        Image(systemName: mark.symbol)
                            .font(.system(size: 11, weight: .semibold))
                            .foregroundStyle(mark.tint)
                            .help(mark.words)
                    } else {
                        Color.clear
                    }
                }
                .frame(width: 12, height: 14)
                VStack(alignment: .leading, spacing: PaneSpace.hairline) {
                    title
                    if let line {
                        Text(line.text)
                            .font(PaneFont.secondary)
                            .foregroundStyle(line.tint)
                            .lineLimit(isProblem ? 2 : 1)
                            .truncationMode(.tail)
                    }
                }
                .frame(minWidth: 0, maxWidth: .infinity, alignment: .leading)
            }
            .contentShape(Rectangle())
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(spoken)
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            .accessibilityHint("Shows its details")
            .accessibilityAction(.default, onOpen)
            .accessibilityActions {
                ForEach(item.actions.filter(\.enabled)) { a in Button(a.title, action: a.perform) }
            }
            // VoiceOver has the same verbs as row actions.
            if hovering || selected, tab == .browse, !item.busy, let verb = item.rowVerb,
               let main = item.actions.first(where: { $0.role == .primary }) {
                Button(verb, action: main.perform).rowChip(.neutral).disabled(!main.enabled)
                    .help(main.title).accessibilityHidden(true)
            }
            // Its place is kept while it is hidden, so a line beside a switch does
            // not reflow under the pointer. It keeps none where no switch follows.
            if hovering || selected || tab == .installed {
                PaneOverflowMenu(label: "Actions for \(entry.name)") { PaneActionMenu(items: item.actions) }
                    .opacity(hovering || selected ? 1 : 0)
                    .accessibilityHidden(true)
            }
            trailing
        }
        .frame(minHeight: 32)
        .paneRow(selected: selected, hovering: hovering)
        .onHover { hovering = $0 }
        .onTapGesture(perform: onOpen)
        .contextMenu { PaneActionMenu(items: item.actions) }
    }

    private var title: some View {
        HStack(spacing: PaneSpace.compact) {
            Text(entry.name)
                .font(item.nameIsIdentifier ? PaneFont.rowTitleMono : PaneFont.rowTitle)
                .foregroundStyle(MarvinTheme.textPrimary)
                .lineLimit(1)
                .truncationMode(.middle)
            if item.isAnthropic, tab == .browse {
                ViewThatFits(in: .horizontal) {
                    PaneAnthropicMark(short: false)
                    PaneAnthropicMark(short: true)
                }
                .layoutPriority(-1)
            }
        }
    }

    @ViewBuilder private var trailing: some View {
        if item.busy {
            ProgressView().controlSize(.small).scaleEffect(0.7).frame(width: 26, height: 18)
                .accessibilityLabel("Working on \(entry.name)")
        } else if tab == .updates {
            if entry.update == .done {
                Image(systemName: "checkmark").font(.system(size: 11, weight: .semibold)).foregroundStyle(MarvinTheme.success)
                    .accessibilityHidden(true)
            }
        } else if let onToggle = item.onToggle {
            PaneEnableToggle(isOn: entry.place == .installed(on: true), name: "\(entry.name), on in this project",
                             help: entry.place == .installed(on: true) ? "On in this project" : "Off in this project",
                             onToggle: onToggle)
        } else if let tag = item.tag {
            Text(tag).font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted).lineLimit(1).fixedSize()
                .help(item.tagHelp ?? "")
        }
    }

    private var spoken: String {
        var parts = [entry.name]
        if let mark { parts.append(mark.words) }
        if item.isAnthropic { parts.append("By Anthropic") }
        if let line { parts.append(line.text) }
        return parts.joined(separator: ". ")
    }
}

// MARK: - Detail

/// Everything about one entry, at a readable width, in one order: what it is,
/// what is wrong, on or off, what you can do, what it brings, where it is from.
@MainActor struct PaneLibraryDetail: View {
    let item: PaneLibraryItem
    /// False where the list already has the screen's one accent button.
    let accent: Bool

    private var entry: LibraryEntry { item.entry }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                about
                if entry.issue != nil || entry.failure != nil { problem }
                if entry.isInstalled { power }
                buttons
                if !item.loads.isEmpty { table("What it loads", item.loads) }
                if !item.facts.isEmpty { table("Where it comes from", item.facts) }
            }
            .padding(.horizontal, MarvinSpace.xl)
            .padding(.vertical, MarvinSpace.l)
            .frame(maxWidth: CGFloat(LibraryLayout.detailMaximum), alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// What it is, in the order a person asks: name, purpose, whose it is.
    private var about: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Text(entry.name)
                .font(item.nameIsIdentifier ? MarvinFont.title.monospaced() : MarvinFont.title)
                .foregroundStyle(MarvinTheme.textPrimary)
                .accessibilityAddTraits(.isHeader)
            Text(entry.summary.isEmpty ? "It has no description." : entry.summary)
                .font(MarvinFont.body)
                .foregroundStyle(entry.summary.isEmpty ? MarvinTheme.textMuted : MarvinTheme.textPrimary)
                .lineSpacing(3)
            ForEach(item.notes, id: \.self) { note in
                Text(note).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).lineSpacing(3)
            }
            if item.isAnthropic || !item.kind.isEmpty {
                HStack(spacing: MarvinSpace.s) {
                    if item.isAnthropic { PaneAnthropicMark(short: false) }
                    if !item.kind.isEmpty { Text(item.kind).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted) }
                }
            }
            if entry.isWaiting {
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.xs) {
                    Image(systemName: LibraryMark.updateWaiting.symbol).font(.system(size: 11, weight: .medium)).accessibilityHidden(true)
                    Text(item.updateSentence ?? "Update available.").font(MarvinFont.label)
                }
                    .foregroundStyle(LibraryMark.updateWaiting.tint)
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private var problem: some View {
        let mark = LibraryMark.of(entry) ?? .advice
        return HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
            Image(systemName: mark.symbol).font(.system(size: MarvinIcon.regular, weight: .semibold)).foregroundStyle(mark.tint)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Text(mark.words).font(MarvinFont.label.weight(.semibold)).foregroundStyle(mark.tint)
                Text(entry.issue?.blocked == true ? entry.issue?.reason ?? "" : entry.failure ?? entry.issue?.reason ?? "")
                    .foregroundStyle(MarvinTheme.textPrimary)
                if let remedy = item.remedy { Text(remedy).foregroundStyle(MarvinTheme.textMuted) }
            }
            .font(MarvinFont.label)
            .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
        }
        .padding(MarvinSpace.l)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous).fill(mark.tint.opacity(0.08)))
        .accessibilityElement(children: .combine)
    }

    private var power: some View {
        HStack(spacing: MarvinSpace.l) {
            VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                Text("On in this project").font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                if let note = item.switchNote {
                    Text(note).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
            if let onToggle = item.onToggle {
                Toggle("On in this project", isOn: Binding(get: { entry.place == .installed(on: true) }, set: onToggle))
                    .toggleStyle(.switch).controlSize(.small).labelsHidden()
                    .disabled(item.busy)
            } else {
                Text(entry.issue?.blocked == true ? "Not loaded" : "Always on").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            }
        }
        .padding(MarvinSpace.l)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous).fill(MarvinTheme.elevated)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous).strokeBorder(MarvinTheme.border, lineWidth: 1))
        )
    }

    /// The main verb, the usual ones, and "…" for the rest.
    private var buttons: some View {
        let main = item.actions.first { $0.role == .primary }
        let others = item.actions.filter { $0.id != main?.id }
        return VStack(alignment: .leading, spacing: MarvinSpace.s) {
            WrapLayout(spacing: MarvinSpace.s, lineSpacing: MarvinSpace.s) {
                if let main {
                    Button(action: main.perform) {
                        HStack(spacing: MarvinSpace.xs) {
                            if item.busy { ProgressView().controlSize(.mini) }
                            Text(main.title)
                        }
                    }
                    .chip(accent ? .filled : .neutral)
                    .disabled(!main.enabled || item.busy)
                    .help(main.help ?? "")
                }
                ForEach(others.filter { !$0.menuOnly }) { a in
                    Button(a.title, action: a.perform).chip(.neutral).disabled(!a.enabled || item.busy).help(a.help ?? "")
                }
                if others.contains(where: \.menuOnly) {
                    PaneOverflowMenu(label: "More actions for \(entry.name)") { PaneActionMenu(items: others.filter(\.menuOnly)) }
                        // The menu reports its glyph's height; a chip's keeps the line level.
                        .frame(height: MarvinIcon.hitMinimum)
                }
            }
            if let note = item.actionNote {
                Text(note).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func table(_ title: String, _ facts: [PaneLibraryFact]) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinDivider()
            Text(title).font(MarvinFont.label.weight(.semibold)).foregroundStyle(MarvinTheme.textPrimary)
                .accessibilityAddTraits(.isHeader)
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: MarvinSpace.l, verticalSpacing: MarvinSpace.s) {
                ForEach(facts) { f in
                    GridRow {
                        Text(f.label).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                            .gridColumnAlignment(.leading)
                            // Two tables under each other share one column edge.
                            .frame(minWidth: 76, alignment: .leading)
                        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.xs) {
                            if f.caution {
                                Image(systemName: "exclamationmark.triangle").font(.system(size: 11, weight: .semibold))
                                    .foregroundStyle(MarvinTheme.warning).accessibilityHidden(true)
                            }
                            Text(f.value).font(f.mono ? MarvinFont.codeSmall : MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }
}

// MARK: - Small parts

extension LibraryMark {
    var tint: Color {
        switch self {
        case .notLoaded, .updateFailed: return MarvinTheme.danger
        case .advice: return MarvinTheme.warning
        case .updateWaiting: return MarvinTheme.info
        }
    }
}

/// "By Anthropic": a seal and the word, or the seal alone where the word has no
/// room. Not the accent: that colour is the person's choice and unchecked as text.
@MainActor struct PaneAnthropicMark: View {
    let short: Bool

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: "checkmark.seal.fill").font(.system(size: 11, weight: .medium))
            if !short { Text("Anthropic").font(PaneFont.secondary).lineLimit(1).fixedSize() }
        }
        .foregroundStyle(MarvinTheme.info)
        .help("Published by Anthropic")
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("By Anthropic")
    }
}

/// A text button that navigates: no fill at rest, the row's fill under the pointer.
private struct PaneQuietButtonStyle: ButtonStyle {
    @State private var hovering = false

    func makeBody(configuration: Configuration) -> some View {
        configuration.label
            .font(MarvinFont.label)
            .foregroundStyle(MarvinTheme.textPrimary)
            .padding(.horizontal, PaneSpace.compact)
            .frame(minHeight: 24)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous)
                    .fill(configuration.isPressed ? MarvinTheme.rowSelected : (hovering ? MarvinTheme.rowHover : .clear)))
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
    }
}
