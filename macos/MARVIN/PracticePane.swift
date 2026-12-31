// PracticePane — the Practice tab inside LeftPane (ADR-0105).
//
// The practice loop, managed top to bottom: what the nightly pass found
// across this project's sessions (failures AND the same acts done right),
// the rules the user accepted from those findings and how they are holding,
// the run log, and the schedule. Every verb here is a POST to
// /api/practice/*; nothing changes MARVIN's behaviour without a click.
//
//   Findings  — turn one into a rule at a place the user picks (ADR-0156),
//               dismiss with a reason, or say that it is solved another way.
//   Rules     — the rule set of the project, MARVIN's rules, the user's own
//               (ADR-0158).
//   Runs      — the log; Run now / Backtest in the header.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor struct PracticePane: View {
    @Environment(MarvinBridge.self) private var bridge

    private enum Section: String, CaseIterable, Identifiable {
        case findings, working, rules, runs
        var id: String { rawValue }
        var label: String {
            switch self {
            case .findings: return "Findings"
            case .working: return "Done right"
            case .rules: return "Rules"
            case .runs: return "Runs"
            }
        }
    }

    @State private var view: PracticeView?
    @State private var loadError: String?
    @State private var busy = false
    @State private var section: Section = .findings
    /// The outcome of the last action, with its KIND (ADR-0114).
    ///
    /// This was a `String?` rendered in one tinted strip with one moon icon
    /// and a four-second timer, so "Rule created for x" and a decode failure
    /// were the same pixels — and the failure was the one guaranteed to
    /// vanish before it was read. A notice now carries its kind, and
    /// `PaneNotice.dismissal` keeps a warning or an error on screen until it
    /// is dismissed.
    @State private var notice: PaneNotice?
    /// The one thing the current notice offers to do — retry a failure, or
    /// undo something reversible.
    @State private var action: (() async -> Void)?
    /// The finding whose dismissal can still be taken back.
    @State private var undoable: String?
    @State private var dismissing: PracticeFinding?
    @State private var dismissReason = ""
    @State private var fixing: PracticeFinding?
    @State private var confirmingReset = false
    @State private var fixNote = ""
    @State private var editingRule: PracticeRule?
    @State private var editingWorking: PracticeWorkingRule?
    @State private var ruleMessage = ""
    @State private var fit: PracticeFit?
    @State private var showFit = false
    @State private var draft: PracticeDraft?
    @State private var draftFor: PracticeFinding?
    @State private var draftForRule: PracticeRule?
    @State private var draftText = ""
    /// The selected row, and which groups are closed (remembered per pane).
    @State private var selection: String?
    @State private var writing = false
    @State private var choosing = false
    @State private var trying: PracticeFinding?
    @State private var lineFor: LineRequest?
    /// A change that ends the review before a commit, waiting for a yes.
    @State private var ending: WorkingChange?
    @State private var heldQuestion: WorkingChange?
    @State private var groups = PaneCollapseStore(pane: "practice")

    /// The snapshot harness shows a finding open (`SurfaceSnapshotPaneKit`).
    /// `seedFit` / `seedDraft` are for the offscreen snapshot harness, which
    /// mounts the sheets that show them without a round trip.
    init(seedSelection: String? = nil, seedFit: PracticeFit? = nil, seedDraft: PracticeDraft? = nil) {
        _selection = State(initialValue: seedSelection)
        _fit = State(initialValue: seedFit)
        _draft = State(initialValue: seedDraft)
        _draftText = State(initialValue: seedDraft?.message ?? "")
    }

    /// A line for the project's file, and what follows when it is saved.
    private struct LineRequest: Identifiable {
        let id = UUID()
        let text: String
        let remove: Bool
        let line: PracticeLine
        let then: () async -> Void
    }

    private struct WorkingChange: Identifiable {
        let id = UUID()
        /// The engine's own sentence about what the change gives up.
        let warning: String
        /// The same change with the user's yes.
        let go: () async -> Void
    }

    private var projectId: String? { bridge.activeProjectId }

    var body: some View {
        VStack(spacing: 0) {
            if projectId == nil {
                practiceHeader(actions: false)
                PaneEmptyView(state: .noProject("repeat failures")).frame(maxHeight: .infinity)
            } else if loadError != nil, view == nil {
                practiceHeader(actions: false)
                PaneEmptyView(
                    state: .couldNotLoad("this project's practice ledger", reason: loadError),
                    actionTitle: "Retry",
                    action: { Task { await refresh() } }
                ).frame(maxHeight: .infinity)
            } else if view == nil {
                practiceHeader(actions: false)
                PaneLoadingView(label: "Reading the practice ledger…")
                Spacer(minLength: 0)
            } else {
                content
                    .sheet(item: $lineFor) { request in
                        PracticeLineSheet(
                            projectId: projectId ?? "", workDir: bridge.projectWorkDir ?? "", text: request.text,
                            remove: request.remove, line: request.line) { Task { await request.then() } }
                    }
                    .confirmationDialog(
                        "Weaken the review before a commit?",
                        isPresented: Binding(get: { ending != nil }, set: { if !$0 { ending = nil } }),
                        presenting: ending
                    ) { pending in
                        Button("Change the Rule", role: .destructive) { Task { await pending.go() } }
                    } message: { pending in
                        Text(pending.warning)
                    }
            }
            if let notice {
                PaneNoticeStrip(
                    notice: notice,
                    actionTitle: undoable == nil ? "Retry" : "Undo",
                    onAction: action.map { a in { Task { await a() } } },
                    onDismiss: { withAnimation { self.notice = nil; self.action = nil; self.undoable = nil } }
                )
            }
        }
        .task(id: projectId) { await refresh() }
        .sheet(item: $dismissing) { finding in dismissSheet(finding) }
        .sheet(item: $fixing) { finding in fixedSheet(finding) }
        .sheet(item: $editingRule, onDismiss: putHeld) { rule in ruleMessageSheet(rule) }
        .sheet(item: $editingWorking, onDismiss: putHeld) { rule in workingMessageSheet(rule) }
        .sheet(isPresented: $showFit) { fitSheet }
        .modifier(ruleSheets)
        .sheet(item: $draftFor) { f in draftSheet(findingId: f.id, rule: nil, finding: f) }
        .sheet(item: $draftForRule, onDismiss: putHeld) { r in draftSheet(findingId: r.fingerprint, rule: r) }
        .modifier(PaneGeometryProbe(name: "PracticePane"))
        // A pane absorbs compression and clips; it never negotiates for
        // width. All seven stay mounted in one ZStack, so the widest
        // intrinsic minimum among them becomes the sidebar's, and the
        // overflow pushes the 44pt rail off the left edge (ADR-0114).
        // Nor for height: measured at ~0pt wide its wrapped text claimed
        // 746pt, more than a window has, and the whole column was pushed up
        // under the title bar (2026-10-31; see FindInFilesView).
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
    }

    /// The sheets of the user's own rules, apart from `body` for the
    /// type-checker's sake.
    private var ruleSheets: some ViewModifier {
        PracticeRuleSheetSet(
            projectId: projectId, workDir: bridge.projectWorkDir, view: view,
            writing: $writing, choosing: $choosing, trying: $trying,
            onView: { view = $0 })
    }

    // MARK: - Content
    //
    // The same shape as Skills and Plugins: the header and the picker are fixed,
    // the rows scroll, and every list is groups of rows from the kit. The first
    // version of this pane put the header INSIDE the scroll view because a header
    // outside it laid out taller than its slot and pushed the icon rail off the
    // window (user, 2026-09-03). The scroll list here is the flexible root and is
    // clipped by the pane's own frame; `PaneGeometryProbe` still records sizes.

    /// One group of the current tab, with what the keyboard needs to walk it.
    private struct GroupPlan {
        let id: String
        let startsCollapsed: Bool
        let rows: [(id: String, title: String)]
    }

    private struct FindingGroups {
        var decide: [PracticeFinding] = []
        var know: [PracticeFinding] = []
        var below: [PracticeFinding] = []
        var decided: [PracticeFinding] = []
        var marvin: [PracticeFinding] = []
    }

    private var findingGroups: FindingGroups {
        var out = FindingGroups()
        for f in (view?.findings ?? []).filter({ !$0.isSuccess }).sorted(by: { $0.value > $1.value }) {
            if f.aboutMarvin == true { out.marvin.append(f); continue }
            switch PracticeGroup.of(state: f.state, covered: f.coveredBy != nil) {
            case .decide: out.decide.append(f)
            case .know: out.know.append(f)
            case .below: out.below.append(f)
            case .decided: out.decided.append(f)
            }
        }
        return out
    }

    private func plans(for tab: Section) -> [GroupPlan] {
        guard let view else { return [] }
        var out: [GroupPlan] = []
        switch tab {
        case .findings:
            let g = findingGroups
            if !view.starters.isEmpty {
                out.append(GroupPlan(id: "starters", startsCollapsed: false, rows: view.starters.map { (id: "starter:\($0.id)", title: $0.title) }))
            }
            out.append(GroupPlan(id: "findings.live", startsCollapsed: false, rows: g.decide.map { (id: $0.id, title: $0.title) }))
            out.append(GroupPlan(id: "findings.know", startsCollapsed: true, rows: g.know.map { (id: $0.id, title: $0.title) }))
            out.append(GroupPlan(id: "findings.below", startsCollapsed: true, rows: g.below.map { (id: $0.id, title: $0.title) }))
            out.append(GroupPlan(id: "findings.done", startsCollapsed: true, rows: g.decided.map { (id: $0.id, title: $0.title) }))
            out.append(GroupPlan(id: "findings.marvin", startsCollapsed: true, rows: g.marvin.map { (id: $0.id, title: $0.title) }))
        case .working:
            out.append(GroupPlan(id: "working", startsCollapsed: false, rows: view.findings.filter { $0.isSuccess }.map { (id: $0.id, title: $0.title) }))
        case .rules:
            out.append(GroupPlan(id: "rules.mine", startsCollapsed: false, rows: view.rules.filter { !$0.isBuiltin }.map { (id: $0.id, title: $0.title) }))
            out.append(GroupPlan(id: "rules.marvin", startsCollapsed: false, rows: (view.working ?? []).map { (id: $0.id, title: $0.title) }))
        case .runs:
            out.append(GroupPlan(id: "runs", startsCollapsed: false, rows: view.runs.map { (id: "run:\($0.id)", title: Self.relative($0.at)) }))
        }
        return out
    }

    private func visibleRows(for tab: Section) -> [(id: String, title: String)] {
        plans(for: tab).filter { !groups.isCollapsed($0.id, default: $0.startsCollapsed) }.flatMap { $0.rows }
    }

    @ViewBuilder
    private var content: some View {
        VStack(spacing: 0) {
            practiceHeader(actions: true)
            if let view, !view.config.enabled {
                // ADR-0136: the loop is opt-in. Off, it reads nothing at night
                // and proposes nothing; the built-in gates keep working.
                PaneNoticeStrip(
                    notice: PaneNotice(kind: .info, headline: "The nightly look back is off. It would read this project's sessions, on this Mac, and propose rules. Your rules work either way."),
                    actionTitle: "Turn On",
                    onAction: { Task { await setSchedule(enabled: true, hour: nil) } })
                    .padding(.bottom, PaneSpace.tight)
            }
            damagedNotice
            // A segmented control cannot shrink: with counts ("Findings 5") the
            // fourth tab was cut off at 260 pt (U4). Counts when they fit,
            // plain labels when they do not.
            ViewThatFits(in: .horizontal) {
                sectionPicker(counts: true)
                sectionPicker(counts: false)
                // Narrower than four labels: a menu, which shrinks.
                sectionPicker(counts: false, menu: true)
            }
            .padding(.horizontal, PaneSpace.gutter)
            .padding(.bottom, PaneSpace.compact)
            PaneScrollList(
                rows: visibleRows(for: section), selection: $selection,
                onActivate: { id in activate(id) },
                onSpace: nil, onEscape: nil
            ) {
                switch section {
                case .findings: findingsTab
                case .working: workingTab
                case .rules: rulesTab
                case .runs: runsTab
                }
                aboutGroups
            }
        }
    }

    @ViewBuilder
    private func sectionPicker(counts: Bool, menu: Bool = false) -> some View {
        let picker = Picker("", selection: $section) {
            ForEach(Section.allCases) { s in
                Text(counts ? sectionLabel(s) : s.label).tag(s)
            }
        }
        .labelsHidden()
        .controlSize(.small)
        if menu {
            picker.pickerStyle(.menu)
        } else {
            picker.pickerStyle(.segmented).fixedSize(horizontal: true, vertical: false)
        }
    }

    private func sectionLabel(_ s: Section) -> String {
        guard let view else { return s.label }
        switch s {
        case .findings:
            let n = findingGroups.decide.count
            return n > 0 ? "\(s.label) \(n)" : s.label
        case .working:
            let n = view.findings.filter { $0.isSuccess }.count
            return n > 0 ? "\(s.label) \(n)" : s.label
        case .rules:
            let own = view.choice.map { $0.set == "own" } ?? true
            let n = (view.working ?? []).filter(\.on).count + (own ? view.rules.filter { !$0.isBuiltin && $0.status == "active" }.count : 0)
            return n > 0 ? "\(s.label) \(n)" : s.label
        case .runs:
            return s.label
        }
    }

    /// Return opens a row; it never says yes to one.
    private func activate(_ id: String) {
        if id.hasPrefix("starter:") { selection = id }
    }

    // MARK: Header

    /// One verb, and the menu: the review found five actions fighting for one
    /// row ("Run no…"). Run now is the pane's point; the rest wait in the menu.
    private func practiceHeader(actions: Bool) -> some View {
        PaneHeader(title: "Practice", symbol: "moon.zzz",
                   subtitle: actions ? (view?.lastRun.map { "ran \(Self.relative($0.at))" } ?? "never run") : nil) {
            if actions {
                PaneActionButton(
                    title: "Run Now", role: .primary, help: "Read every session that changed since the last run and update the findings.",
                    disabled: busy
                ) { Task { await runNow(force: false) } }
                PaneOverflowMenu(label: "More actions for Practice") {
                    Button("New Rule…") { writing = true }.disabled(!ownList)
                        .help(ownList ? "Write a rule in your own words." : "Switch the working rules to “Your own” first.")
                    Button("Working Rules…") { choosing = true }
                        .help("No rules, MARVIN’s rules, or your own.")
                    Divider()
                    Button("Backtest: Re-read Every Transcript") { Task { await runNow(force: true) } }
                        .disabled(busy)
                        .help("Re-read every transcript from scratch. This is how the weights get tuned: rank what actually cost the most.")
                    Button("Fit Weights from Outcomes…") { Task { await fitWeights(apply: false) } }
                        .disabled(busy)
                        .help("Fit the five score weights from what became of earlier findings. Shows the proposal; nothing changes until you apply.")
                    Divider()
                    Button("Refresh") { Task { await refresh() } }.disabled(busy)
                    Button("Open the Practice Guide") {
                        NSWorkspace.shared.open(URL(string: MarvinRepository.document("docs/guides/practice.md"))!)
                    }
                    .help("What it looks for, the tiers, verification, and a first-session walkthrough.")
                }
            }
        }
    }

    // MARK: Findings

    @ViewBuilder
    private var findingsTab: some View {
        if let view {
            let g = findingGroups
            let calibrating = view.sessionsSeen < view.config.thresholds.minSessions
            if calibrating {
                coldStartNotice(view)
            }
            if !view.starters.isEmpty {
                PaneGroup(
                    store: groups, id: "starters", title: "Proven in your other projects", count: view.starters.count, tint: Color.accentColor,
                    help: "Rules confirmed in your other projects that this project has no rule for. Adopting one copies it here and starts its own verification clock."
                ) {
                    ForEach(view.starters) { s in starterRow(s) }
                }
            }
            if g.decide.isEmpty && g.know.isEmpty && g.below.isEmpty && g.decided.isEmpty && g.marvin.isEmpty {
                PaneEmptyView(
                    state: .nothingYet("findings",
                        hint: view.lastRun == nil
                            ? "Something that goes wrong in three sessions of this project appears here, with a rule against it. Use Run Now to read the sessions there are."
                            : "Nothing went wrong in three sessions yet. When it does, it appears here after the next run, with a rule against it."))
            } else {
                PaneGroup(
                    store: groups, id: "findings.live", title: "Needs a decision", count: g.decide.count, tint: MarvinTheme.warning,
                    help: "Priority: " + PracticeScoreBand.legend
                ) {
                    if g.decide.isEmpty { PaneNote(text: "Nothing waiting. Findings that clear the bar appear here, highest priority first.") }
                    ForEach(g.decide) { f in findingRow(f) }
                }
                if !g.know.isEmpty {
                    PaneGroup(
                        store: groups, id: "findings.know", title: "Good to know", count: g.know.count,
                        help: "Nothing to decide: facts that no rule can change, and what a rule already takes care of.", startsCollapsed: true
                    ) {
                        ForEach(g.know) { f in findingRow(f) }
                    }
                }
                if !g.below.isEmpty {
                    PaneGroup(
                        store: groups, id: "findings.below", title: "Below the proposal bar", count: g.below.count,
                        help: "Seen, but not yet in enough sessions or not valuable enough to propose a rule.", startsCollapsed: true
                    ) {
                        ForEach(g.below) { f in findingRow(f) }
                    }
                }
                if !g.decided.isEmpty {
                    PaneGroup(
                        store: groups, id: "findings.done", title: "Decided", count: g.decided.count,
                        help: "You made a rule of it, solved it or dismissed it. MARVIN checks in the next sessions whether a rule or a fix holds. If not, it is back under “Needs a decision”.", startsCollapsed: true
                    ) {
                        ForEach(g.decided) { f in findingRow(f) }
                    }
                }
                if !g.marvin.isEmpty {
                    PaneGroup(
                        store: groups, id: "findings.marvin", title: "About MARVIN itself", count: g.marvin.count,
                        help: "No rule of yours can change these. Each one says what you can do.", startsCollapsed: true
                    ) {
                        ForEach(g.marvin) { f in findingRow(f) }
                    }
                }
            }
        }
    }

    /// A project MARVIN has not worked in enough yet. Says what already applies
    /// and how far it is from its first proposal.
    private func coldStartNotice(_ view: PracticeView) -> some View {
        let need = view.config.thresholds.minSessions
        let builtins = (view.working ?? []).filter(\.on).count
        let globals = view.rules.filter { !$0.isBuiltin && $0.isGlobal && $0.status == "active" }.count
        let inForce = "\(builtins) of MARVIN's rules\(globals > 0 ? " and \(globals) global rule\(globals == 1 ? "" : "s")" : "")"
        return PaneNoticeStrip(notice: PaneNotice(
            kind: .info,
            headline: "New project: \(view.sessionsSeen) of \(need) sessions before the first proposal. Already at work: \(inForce)."))
    }

    private func starterRow(_ s: PracticeStarterRule) -> some View {
        let id = "starter:\(s.id)"
        return PaneListRow(
            rowID: id, title: s.title, titleIsSentence: true, leading: .glyph(tierGlyph(s.tier), tierTint(s.tier)),
            secondary: "Confirmed in \(s.confirmedIn.count) project\(s.confirmedIn.count == 1 ? "" : "s") · \(PracticePlace.word(s.tier))",
            selected: selection == id,
            // What it tells MARVIN is what the click gives, so it is read first.
            items: selection == id
                ? [PaneRowItem(id: "adopt", title: "Adopt", role: .primary, enabled: !busy,
                               help: "Copy this rule here and start its own verification clock.", perform: { Task { await adopt(s) } })]
                : [PaneRowItem(id: "read", title: "Read the Rule", help: "Shows what the rule tells MARVIN. You can adopt it then.", perform: { selection = id })],
            onSelect: { selection = id },
            showsDetail: selection == id,
            detail: {
                ExactText(text: ActText(s.message), isCode: false)
                    .help(s.fingerprint)
            })
    }

    @ViewBuilder
    private var workingTab: some View {
        if let view {
            let wins = view.findings.filter { $0.isSuccess }
            if wins.isEmpty {
                PaneEmptyView(state: .nothingYet("confirmed practices", hint: "A success needs three sessions to count."))
            } else {
                PaneGroup(
                    store: groups, id: "working", title: "Done right", count: wins.count, tint: GitDecorationColor.added,
                    help: "The same acts done right. These are the denominator for every rate on the Findings tab and the evidence that a rule held."
                ) {
                    ForEach(wins) { f in findingRow(f) }
                }
            }
        }
    }

    private func findingRow(_ f: PracticeFinding) -> some View {
        let tint = stateTint(f.state)
        let band = PracticeScoreBand.band(f.value, proposalBar: view?.config.thresholds.minValue ?? 0.6)
        var trailingText: String?
        var trailingTint = MarvinTheme.textMuted
        switch f.state {
        case "regressed": trailingText = "Regressed"; trailingTint = tint
        case "confirmed", "practice": trailingText = f.isSuccess ? nil : "Confirmed"; trailingTint = tint
        case "fixed": trailingText = "Solved"; trailingTint = tint
        case "dismissed": trailingText = "Dismissed"
        case "active": trailingText = "Rule on"; trailingTint = tint
        default: break
        }
        if f.coveredBy != nil, PracticeGroup.of(state: f.state, covered: true) == .know { trailingText = "Covered"; trailingTint = MarvinTheme.textMuted }
        return PaneListRow(
            rowID: f.id, title: f.title, titleIsIdentifier: f.say == nil, titleIsSentence: f.say != nil,
            leading: .glyph(stateGlyph(f.state), tint),
            secondary: summary(f, band: ["proposed", "observed"].contains(f.state) ? band : nil),
            trailingText: trailingText, trailingTint: trailingTint,
            selected: selection == f.id,
            items: f.isSuccess ? [] : reading(f.id, findingItems(f)),
            menuLabel: "More actions for \(f.title)",
            onSelect: { selection = f.id },
            showsDetail: selection == f.id,
            detail: { findingDetail(f) })
    }

    /// Under a closed row the text of a rule is cut, so what makes the rule do
    /// more waits behind “Read the Rule”.
    private func reading(_ id: String, tier: String? = nil, _ items: [PaneRowItem]) -> [PaneRowItem] {
        let waiting = items.filter { PracticeConsent.widens($0.id, tier: tier) }
        guard selection != id, !waiting.isEmpty else { return items }
        let read = PaneRowItem(id: "read", title: "Read the Rule", role: waiting.contains { $0.role == .primary } ? .primary : .normal,
                               help: "Shows what the rule tells MARVIN. You can change what it does then.", perform: { selection = id })
        return [read] + items.filter { item in !waiting.contains { $0.id == item.id } }
    }

    private func canApprove(_ f: PracticeFinding) -> Bool {
        f.template && f.coveredBy == nil && (f.state == "proposed" || (f.state == "regressed" && f.ruleId == nil))
    }

    /// The text that a yes to this finding is for: a new rule's, or that of the rule that stands.
    private func offer(_ f: PracticeFinding) -> PracticeConsent.Offer? {
        if !canApprove(f), let id = f.ruleId, let rule = view?.rules.first(where: { $0.id == id }) { return .init(text: rule.message, tier: rule.tier) }
        return .init(text: f.ruleText, tier: f.tier)
    }

    /// What “Make It Firmer” turns the rule of a finding into, when it has such a level.
    private func firmer(_ f: PracticeFinding) -> String? {
        guard let rule = view?.rules.first(where: { $0.id == f.ruleId }) else { return nil }
        return PracticeConsent.firmer(rule.tier).flatMap { rule.levels?.contains($0) == true ? $0 : nil }
    }

    /// One primary verb per finding; everything else is in the menu. The review
    /// found four buttons per card in small grey text.
    private func findingItems(_ f: PracticeFinding) -> [PaneRowItem] {
        var items: [PaneRowItem] = []
        let isTold = offer(f) != nil
        if f.state == "regressed", f.ruleId != nil, f.coveredBy == nil {
            items.append(PaneRowItem(id: "escalate", title: "Make It Firmer", systemImage: "arrow.up.circle", role: .primary, enabled: !busy && firmer(f) != nil,
                                     help: offer(f) != nil && firmer(f) == nil ? "Nothing is firmer than what this rule does now." : "The rule is not holding. Advice becomes a reminder, a reminder becomes a stop, and the check starts again.", perform: { Task { await escalate(f) } }))
        }
        if canApprove(f) {
            let places = PracticePlace.offered(f.places ?? ["prompt", "nudge", "deny"], recommended: f.recommended)
            for (i, place) in places.enumerated() {
                let allowed = ownList || place == .file
                let shown = i == 0 && allowed
                items.append(PaneRowItem(
                    id: "place-\(place.rawValue)", title: shown ? place.action : place.menuTitle,
                    role: shown ? .primary : .normal, enabled: !busy && allowed && isTold,
                    help: !isTold ? PracticeConsent.notSent : allowed ? (i == 0 ? "Recommended. " : "") + place.explanation : "Switch the working rules to “Your own” first.",
                    perform: { Task { await approve(f, at: place) } }))
            }
            items.append(PaneRowItem(id: "approve-global", title: "Accept for Every Project", enabled: !busy && ownList && isTold, perform: {
                if let tier = f.tier { Task { await approve(f, tier: tier, global: true) } }
            }))
            items.append(PaneRowItem(id: "try", title: "Try It First…", systemImage: "clock.arrow.circlepath", enabled: !busy,
                                     help: "What this rule would have done in the last 30 days.", perform: { trying = f }))
        }
        if ["dismissed", "fixed"].contains(f.state) {
            items.append(PaneRowItem(id: "undo", title: "Undo", systemImage: "arrow.uturn.backward", enabled: !busy,
                                     help: "Puts it back where it stood.", perform: { Task { await undo(f.id) } }))
        }
        let decidable = ["proposed", "observed", "report", "regressed"].contains(f.state)
        if f.template && decidable && f.coveredBy == nil {
            items.append(PaneRowItem(id: "draft", title: "Draft the Message…", systemImage: "text.badge.star", enabled: !busy,
                                     help: "Ask a read-only model to write the rule from this finding's totals. One small model call; you accept or discard.",
                                     perform: { draftText = ""; draft = nil; draftFor = f }))
        }
        if decidable {
            items.append(PaneRowItem(id: "fixed", title: "Solved Another Way…", systemImage: "wrench.and.screwdriver", enabled: !busy,
                                     help: "You changed something else: a script, a setting, a habit. MARVIN then checks in the next sessions whether it holds.",
                                     perform: { fixNote = ""; fixing = f }))
            items.append(PaneRowItem(id: "dismiss", title: "Dismiss…", systemImage: "xmark.circle", enabled: !busy,
                                     help: "Silence it, with a reason. It returns if it is seen in twice as many sessions.",
                                     perform: { dismissReason = ""; dismissing = f }))
        }
        return items
    }

    /// The one secondary line of a finding: the verdict if there is one,
    /// otherwise how often and when.
    private func summary(_ f: PracticeFinding, band: PracticeScoreBand?) -> String {
        if let v = verification(f) { return v }
        var parts = [band.map { "\($0.label) priority" }].compactMap { $0 }
        parts.append(f.rate.flatMap { PracticeShare.judged(f.distinctSessions, rate: $0) }
            ?? "\(f.distinctSessions) session\(f.distinctSessions == 1 ? "" : "s")")
        parts.append("last \(Self.relative(f.lastSeen))")
        return parts.joined(separator: " · ")
    }

    private func verification(_ f: PracticeFinding) -> String? {
        guard let after = f.sessionsAfter, let rec = f.recurrenceAfter, f.ruleId != nil || f.fixNote != nil else { return nil }
        return PracticeShare.since(f.ruleId != nil ? "rule" : "fix", hits: rec, of: after,
                                   before: f.baseline.map { ($0.hits, $0.sessions) })
    }

    /// What a selected finding adds: the evidence, the whole tally, and — for a
    /// finding with a score — what the score means.
    @ViewBuilder
    private func findingDetail(_ f: PracticeFinding) -> some View {
        VStack(alignment: .leading, spacing: PaneSpace.tight) {
            if let rule = f.coveredBy {
                Text("Covered by the rule “\(rule)” There is nothing to accept.").foregroundStyle(MarvinTheme.textPrimary)
            } else if canApprove(f) || (f.state == "regressed" && f.ruleId != nil) {
                offerDetail(f)
            }
            if !f.latestDetail.isEmpty { ExactText(text: ActText(f.latestDetail), isCode: false, color: MarvinTheme.textMuted) }
            Text(metaLine(f))
            if !f.isSuccess {
                Text("Priority \(PracticeScoreBand.summary(f.value, proposalBar: view?.config.thresholds.minValue ?? 0.6)). \(PracticeScoreBand.legend)")
            }
            if let reason = f.dismissReason, f.state == "dismissed" { Text("Dismissed: \(reason)") }
            if f.state == "dismissed", view?.rules.contains(where: { $0.id == f.retiredRuleId && $0.status == "retired" }) == true {
                Text("Its rule was switched off with it. Undo leaves the rule off; you can switch it on under Rules.")
            }
            if let note = f.fixNote, !note.isEmpty, f.state == "fixed" { Text("Solved: \(note)") }
            if let advice = f.advice, !f.isSuccess { Text(advice) }
            if ownList, canApprove(f), let place = f.recommended.flatMap(PracticePlace.init(rawValue:)) {
                Text("Recommended: \(place.title). \(place.explanation)")
            }
        }
        .font(PaneFont.secondary)
        .foregroundStyle(MarvinTheme.textMuted)
        .fixedSize(horizontal: false, vertical: true)
        .help(f.id)
    }

    /// The text that is agreed to, whole; without it the buttons wait.
    @ViewBuilder
    private func offerDetail(_ f: PracticeFinding) -> some View {
        if let offer = offer(f) {
            if let say = f.ruleId == nil ? f.ruleSay : view?.rules.first(where: { $0.id == f.ruleId })?.ruleSay {
                Text(say).foregroundStyle(MarvinTheme.textPrimary)
            }
            Text("What the assistant is told").font(PaneFont.group)
            ExactText(text: offer.text, isCode: false)
            if f.ruleId == nil {
                Text("Accepted for every project, it would be: \(PracticePlace.word(offer.tier))")
            } else if let firmer = firmer(f) {
                Text("Now: \(PracticePlace.word(offer.tier)). Made firmer: \(PracticePlace.word(firmer)).")
            } else {
                Text("Now: \(PracticePlace.word(offer.tier))")
            }
        } else {
            Label { Text(PracticeConsent.notSent).foregroundStyle(MarvinTheme.textPrimary) } icon: {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(MarvinTheme.warning)
            }
        }
    }

    /// The extras the secondary line leaves out: what it cost, and when.
    private func metaLine(_ f: PracticeFinding) -> String {
        "\(Self.compact(f.costTotal)) \(f.unit) · first seen \(Self.relative(f.firstSeen)) · last seen \(Self.relative(f.lastSeen))"
    }

    func fixedSheet(_ f: PracticeFinding) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Solved another way",
                message: "\(PracticeChoiceWords.sentence(f.title)) MARVIN looks at the next \(view?.config.verifyWindow ?? 5) sessions: if it keeps happening, it comes back here; if not, it is confirmed."
            )
            TextField("What did you change?", text: $fixNote)
                .textFieldStyle(.roundedBorder)
            MarvinSheetFooter {
                Button("Cancel", role: .cancel) { fixing = nil }
                    .keyboardShortcut(.cancelAction)
                Button("Mark Solved") { Task { await markFixed(f, note: fixNote); fixing = nil } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(fixNote.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .marvinSheet(width: 420)
    }

    // MARK: Rules

    /// The project works with the user's own list, so rules can be added.
    private var ownList: Bool { view?.choice.map { $0.set == "own" } ?? true }

    /// A rules file that could not be read is never silent.
    @ViewBuilder
    private var damagedNotice: some View {
        if view?.setsDamaged == true {
            PaneNoticeStrip(
                notice: PaneNotice(
                    kind: .error, headline: "Your choice of working rules cannot be used.",
                    detail: "It is damaged, or names something this version does not know. Until you choose again MARVIN’s rules are all on, as they are built. A damaged file is kept."),
                actionTitle: "Choose…", onAction: { choosing = true })
                .padding(.bottom, PaneSpace.tight)
        }
        if let left = view?.unreadable, left > 0 {
            PaneNoticeStrip(notice: PaneNotice(
                kind: .warning, headline: "\(left) damaged record\(left == 1 ? "" : "s") could not be read and \(left == 1 ? "is" : "are") not shown."))
                .padding(.bottom, PaneSpace.tight)
        }
        if let reason = view?.rulesUnreadable {
            PaneNoticeStrip(notice: PaneNotice(
                kind: .error, headline: PracticeRulesTrouble.headline, detail: PracticeRulesTrouble.detail(reason)))
                .padding(.bottom, PaneSpace.tight)
        } else if let kept = view?.rulesKept {
            PaneNoticeStrip(
                notice: PaneNotice(kind: .warning, headline: "A damaged rules file was set aside \(Self.relative(kept.at)). Rules may be missing here."),
                actionTitle: "Show the File",
                onAction: { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: kept.file)]) })
                .padding(.bottom, PaneSpace.tight)
        }
    }

    @ViewBuilder
    private var rulesTab: some View {
        if let view {
            let mine = view.rules.filter { !$0.isBuiltin }
            let set = view.choice?.set ?? "own"
            PaneListRow(
                rowID: "rules.set", title: "Working rules: \(PracticeChoiceWords.title(set))",
                leading: .glyph("list.bullet.rectangle"),
                secondary: PracticeChoiceWords.status(
                    set, own: mine.filter { $0.status == "active" }.count, marvin: view.working?.filter(\.on).count ?? 0),
                selected: selection == "rules.set",
                items: [PaneRowItem(id: "choose", title: "Change…", role: .primary, enabled: !busy, perform: { choosing = true })],
                onSelect: { selection = "rules.set" }, showsDetail: selection == "rules.set",
                detail: {
                    Text(PracticeChoiceWords.protection)
                        .font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                })
            PaneGroup(
                store: groups, id: "rules.mine", title: "Your rules", count: mine.filter { $0.status == "active" }.count, tint: Color.accentColor,
                help: "Rules you wrote, and rules you accepted from findings."
            ) {
                if !ownList, !mine.isEmpty {
                    PaneNote(text: "Set aside while this project works with “\(PracticeChoiceWords.title(set))”. They come back with “Your own”.")
                }
                if mine.isEmpty {
                    PaneNote(text: ownList
                        ? "No rules of your own yet. Write one with New Rule in the menu above, or accept a finding."
                        : "Rules of your own need the choice “Your own”.")
                }
                ForEach(mine) { r in ruleRow(r) }
            }
            if let working = view.working {
                PaneGroup(
                    store: groups, id: "rules.marvin", title: "MARVIN’s rules", count: working.filter(\.on).count,
                    help: "The way of working MARVIN comes with. With “Your own” you can change each one or switch it off."
                ) {
                    if !ownList {
                        PaneNote(text: set == "blank"
                            ? "All off. Choose “Your own” to use some of them."
                            : "On as they are built. Choose “Your own” to change them.")
                    }
                    ForEach(working) { r in workingRow(r) }
                }
            }
            if let off = view.offFindings, off > 0 {
                PaneNote(text: "\(off) finding\(off == 1 ? " is" : "s are") not shown, because the rule behind \(off == 1 ? "it" : "them") is off here.")
            }
        }
    }

    /// One of MARVIN's rules: what it asks, how firmly, and how often it acted.
    private func workingRow(_ r: PracticeWorkingRule) -> some View {
        var items: [PaneRowItem] = []
        func item(_ id: String, _ title: String, _ change: [String: Any], role: PaneRowAction.Role = .normal) {
            items.append(PaneRowItem(id: id, title: title, role: role, enabled: !busy,
                                     perform: { Task { await ask(r, change) } }))
        }
        if !ownList {
            // The group's note says how to change them.
        } else if r.on {
            for place in (r.levels ?? []).compactMap(PracticePlace.init(rawValue:)) where place.rawValue != r.tier {
                item("tier-\(place.rawValue)", place.menuTitle, ["tier": place.rawValue])
            }
            if r.canAlways, r.tier == "deny" {
                if r.brake == "always" {
                    item("brake-twice", PracticeBrakeWords.giveWay(passes: r.passes), ["brake": "twice"])
                } else {
                    item("brake-always", "Always Stop", ["brake": "always"])
                }
            }
            if r.tier == "deny" {
                items.append(PaneRowItem(id: "edit", title: "Edit Message…", systemImage: "pencil", enabled: !busy,
                                         perform: { ruleMessage = r.message ?? ""; editingWorking = r }))
            }
            item("off", "Switch Off", ["on": false], role: .destructive)
        } else {
            item("on", "Switch On", ["on": true], role: .primary)
        }
        let brake = r.tier == "deny" ? PracticeBrakeWords.text(brake: r.brake, passes: r.passes) : ""
        return PaneListRow(
            rowID: r.id, title: r.title, titleIsSentence: true,
            leading: .glyph(r.on ? tierGlyph(r.tier) : "pause.circle", r.on ? tierTint(r.tier) : MarvinTheme.textMuted),
            secondary: r.note ?? (r.counted == false
                ? PracticeBrakeWords.notCounted(tier: r.tier)
                : PracticeBrakeWords.tally(fired: r.fired, passed: r.bypasses, since: r.since.map(Self.day))),
            trailingText: r.on ? PracticePlace.word(r.tier) : "Off",
            selected: selection == r.id, items: reading(r.id, tier: r.tier, items), menuLabel: "More actions for \(r.title)",
            onSelect: { selection = r.id },
            showsDetail: selection == r.id,
            detail: {
                VStack(alignment: .leading, spacing: PaneSpace.tight) {
                    if let note = r.note { Text(note).foregroundStyle(MarvinTheme.textPrimary) }
                    if !brake.isEmpty { Text(brake) }
                    if r.tier == "deny", !r.canAlways { Text(PracticeBrakeWords.noAlways) }
                    if r.tier == "prompt" { Text(PracticePlace.prompt.explanation) }
                    if let message = r.message {
                        Text("Your message").font(PaneFont.group)
                        ExactText(text: ActText(message), isCode: false)
                    }
                }
                .font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .help(r.id)
            })
    }

    private func ruleRow(_ r: PracticeRule) -> some View {
        let active = r.status == "active"
        let working = active && ownList
        var items: [PaneRowItem] = []
        if !active {
            items.append(PaneRowItem(id: "reactivate", title: "Switch On", role: ownList ? .primary : .normal, enabled: !busy,
                                     perform: { Task { await setRule(r, status: "active") } }))
        } else if r.suggestGlobal == true, !r.isGlobal {
            items.append(PaneRowItem(id: "promote", title: "Use Everywhere", role: ownList ? .primary : .normal, enabled: !busy,
                                     help: "Confirmed in \(r.confirmedIn ?? 0) projects. Make it a rule in every project.",
                                     perform: { Task { await setRule(r, global: true) } }))
        }
        if active {
            if r.inFile != nil {
                items.append(PaneRowItem(id: "line-out", title: "Take It Out of \(r.inFile ?? "the File")…", enabled: !busy,
                                         perform: { Task { await showLine(r.message, remove: true) } }))
            } else {
                items.append(PaneRowItem(id: "line-in", title: "Write It into the Project’s File…", enabled: !busy,
                                         perform: { Task { await showLine(r.message, remove: false) } }))
            }
            if r.tier != "file" {
                for place in (r.levels ?? []).compactMap(PracticePlace.init(rawValue:)) where place.rawValue != r.tier {
                    items.append(PaneRowItem(id: "tier-\(place.rawValue)", title: place.menuTitle, enabled: !busy, help: place.explanation,
                                             perform: { Task { await setRule(r, tier: place.rawValue) } }))
                }
                items.append(PaneRowItem(id: "edit", title: "Edit Message…", systemImage: "pencil", enabled: !busy, perform: { ruleMessage = r.message; editingRule = r }))
                if !r.fingerprint.hasPrefix("manual:") {
                    items.append(PaneRowItem(id: "draft", title: "Draft the Message with the Model…", systemImage: "text.badge.star", enabled: !busy,
                                             perform: { draftText = ""; draft = nil; draftForRule = r }))
                }
                if !r.isGlobal && r.suggestGlobal != true {
                    items.append(PaneRowItem(id: "promote-menu", title: "Use in Every Project", enabled: !busy, perform: { Task { await setRule(r, global: true) } }))
                }
            }
            items.append(PaneRowItem(id: "retire", title: "Switch Off", role: .destructive, enabled: !busy,
                                     help: r.inFile.map { "The line in \($0) stays until you take it out." },
                                     perform: { Task { await setRule(r, status: "retired") } }))
        }
        let state = !active ? "Off" : r.tier != "file" ? (working ? PracticePlace.word(r.tier) : "Set aside")
            : (r.inFile == nil ? "Not in the file" : PracticePlace.file.word)
        return PaneListRow(
            rowID: r.id, title: r.title, titleIsSentence: true,
            leading: .glyph(active ? tierGlyph(r.tier) : "pause.circle", working ? tierTint(r.tier) : MarvinTheme.textMuted),
            secondary: r.note ?? r.whenText ?? r.ruleSay ?? r.message,
            trailingText: state, trailingHelp: r.inFile.map { "One line of \($0)" },
            selected: selection == r.id, items: reading(r.id, tier: r.tier, items), menuLabel: "More actions for \(r.title)",
            onSelect: { selection = r.id },
            showsDetail: selection == r.id,
            detail: {
                VStack(alignment: .leading, spacing: PaneSpace.tight) {
                    if let note = r.note { Text(note).foregroundStyle(MarvinTheme.textPrimary) }
                    if let say = r.ruleSay { Text(say).foregroundStyle(MarvinTheme.textPrimary) }
                    ExactText(text: ActText(r.message), isCode: false)
                    if r.tier == "deny" { Text(PracticeBrakeWords.text(brake: r.brake, passes: "twice")) }
                    if r.tier == "nudge" || r.tier == "deny" {
                        Text("\(PracticeBrakeWords.tally(fired: Double(r.metrics.fired), passed: Double(r.metrics.bypasses))) · since \(Self.relative(r.acceptedAt))\(r.isGlobal ? " · every project" : "")")
                    }
                    if let file = r.inFile { Text("One line of \(file).") }
                    if let n = r.confirmedIn, r.suggestGlobal == true { Text("Confirmed in \(n) projects.") }
                }
                .font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            })
    }

    // MARK: Runs

    @ViewBuilder
    private var runsTab: some View {
        if let view {
            if view.runs.isEmpty {
                PaneEmptyView(state: .nothingYet("runs", hint: "Run Now reads this project's sessions and records what it found."))
            } else {
                PaneGroup(store: groups, id: "runs", title: "Runs", count: view.runs.count, help: "The nightly pass and the runs you started, newest first.") {
                    ForEach(view.runs) { run in runRow(run) }
                }
            }
        }
    }

    private func runRow(_ run: PracticeRun) -> some View {
        let id = "run:\(run.id)"
        return PaneListRow(
            rowID: id, title: "\(Self.relative(run.at)) · \(PracticeRunWords.title(run.trigger))", leading: .glyph("clock"),
            secondary: PracticeRunWords.summary(read: run.sessionsRead, new: run.findingsNew, proposed: run.proposed),
            trailingText: run.regressed > 0 ? "\(run.regressed) did not hold" : (run.confirmed > 0 ? "\(run.confirmed) held" : nil),
            trailingSymbol: run.regressed > 0 ? "exclamationmark.triangle.fill" : nil,
            trailingTint: run.regressed > 0 ? GitDecorationColor.deleted : MarvinTheme.textMuted,
            selected: selection == id, onSelect: { selection = id }, showsDetail: selection == id,
            detail: {
                Text(PracticeRunWords.detail(again: run.recurring, counted: run.occurrences, open: run.sessionsSkippedLive, ms: run.durationMs))
                    .font(PaneFont.secondary).foregroundStyle(MarvinTheme.textMuted)
            })
    }

    // MARK: Schedule and guide

    /// Reference, read once, so it follows the rows rather than preceding them.
    @ViewBuilder
    private var aboutGroups: some View {
        if let view {
            PaneGroup(store: groups, id: "about.schedule", title: "Schedule", help: "When the nightly pass runs, how far back it reads, and a reset.", startsCollapsed: true) {
                VStack(alignment: .leading, spacing: PaneSpace.standard) {
                    Toggle(isOn: Binding(
                        get: { view.config.enabled },
                        set: { on in Task { await setSchedule(enabled: on, hour: nil) } }
                    )) { Text("Run nightly").font(PaneFont.secondary) }
                    .toggleStyle(.switch).controlSize(.mini)
                    Stepper(value: Binding(
                        get: { view.config.hour },
                        set: { h in Task { await setSchedule(enabled: nil, hour: h) } }
                    ), in: 0...23) {
                        Text(String(format: "at %02d:00", view.config.hour)).font(PaneFont.secondaryMono)
                    }
                    Stepper(value: Binding(
                        get: { view.config.windowDays ?? 45 },
                        set: { d in Task { await setSchedule(enabled: nil, hour: nil, windowDays: d) } }
                    ), in: 1...365, step: 5) {
                        Text("read the last \(view.config.windowDays ?? 45) days").font(PaneFont.secondaryMono)
                    }
                    .help("Sessions older than this age out of every count. Watermarks stay, so nothing is re-read.")
                    if let fitInfo = view.config.fit {
                        Text("Weights fitted \(Self.relative(fitInfo.at)) · \(fitInfo.method) · \(fitInfo.labelled)/\(fitInfo.samples) labelled · ρ \(String(format: "%.2f", fitInfo.rho))")
                            .font(PaneFont.secondaryMono).foregroundStyle(MarvinTheme.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    } else {
                        Text("Weights: hand-set defaults").font(PaneFont.secondaryMono).foregroundStyle(MarvinTheme.textMuted)
                    }
                    PaneActionButton(title: "Reset Findings…", role: .tinted(GitDecorationColor.deleted),
                                     help: "Clear every finding, watermark and run record for this project. Rules stay; the next run re-reads the window and re-attaches findings to their rules.",
                                     disabled: busy) {
                        confirmingReset = true
                    }
                    .confirmationDialog("Reset this project's findings?", isPresented: $confirmingReset) {
                        Button("Reset Findings", role: .destructive) { Task { await resetFindings() } }
                    } message: {
                        Text(PracticeRunWords.reset)
                    }
                }
                .padding(.horizontal, PaneSpace.gutter)
                .padding(.vertical, PaneSpace.compact)
            }
            PaneGroup(store: groups, id: "about.how", title: "How this works", help: "What Practice looks for and what it will never do.", startsCollapsed: true) {
                VStack(alignment: .leading, spacing: PaneSpace.standard) {
                    Text("Rules for how the assistant works in this project. MARVIN brings its own, you can write yours, and it proposes one when the same thing goes wrong in several sessions.")
                    howEntry("Every night", "Plain code reads this project's sessions on this Mac and counts what went wrong, and the same act done right, so a finding carries a rate.")
                    howEntry("Findings", "Three sessions and a priority of 0.6 make a finding. Turn it into a rule, say that you solved it another way, or dismiss it with a reason.")
                    howEntry("Priority", PracticeScoreBand.legend)
                    howEntry("Rules and advice", "A stop is enforced: the step is refused until the rule is met. Reminders and advice can be ignored by the assistant.")
                    howEntry("Your own rules", "Write one in plain words, say when it applies, and try it on the last 30 days before you add it.")
                    howEntry("Does it hold?", "Each rule keeps the rate it was accepted at. It did not hold when at least two later sessions, and a fair share of them, show the same again. Five sessions below that confirm it.")
                    howEntry("MARVIN's rules", "The way of working MARVIN comes with. Keep it, change it, or work without any.")
                    howEntry("Protection", PracticeChoiceWords.protection)
                    howEntry("Never", "No model reads your sessions, and nothing changes without your click. Drafting a message is the only model call, and it sees totals only.")
                    Text("Full guide: docs/guides/practice.md").font(PaneFont.secondaryMono)
                }
                .font(PaneFont.secondary)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, PaneSpace.gutter)
                .padding(.vertical, PaneSpace.compact)
            }
        }
    }

    private func howEntry(_ title: String, _ body: String) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(title).font(PaneFont.group).foregroundStyle(MarvinTheme.textPrimary)
            Text(body)
        }
    }

    // MARK: State words

    private func stateTint(_ state: String) -> Color {
        switch state {
        case "proposed": return MarvinTheme.warning
        case "active": return MarvinTheme.info
        case "regressed": return GitDecorationColor.deleted
        case "confirmed", "practice": return GitDecorationColor.added
        case "fixed": return MarvinTheme.info
        case "report": return MarvinTheme.plan
        default: return MarvinTheme.textMuted
        }
    }

    /// The shape says the state; the colour only agrees.
    private func stateGlyph(_ state: String) -> String {
        switch state {
        case "proposed": return "lightbulb.fill"
        case "observed": return "circle.dotted"
        case "active": return "checkmark.circle"
        case "regressed": return "arrow.uturn.down.circle.fill"
        case "confirmed", "practice": return "checkmark.seal.fill"
        case "fixed": return "wrench.and.screwdriver.fill"
        case "dismissed": return "xmark.circle"
        case "report": return "doc.text"
        default: return "circle"
        }
    }

    private func tierGlyph(_ tier: String) -> String {
        switch tier {
        case "deny": return "hand.raised.fill"
        case "nudge": return "bell.fill"
        case "file": return "doc.plaintext"
        default: return "text.bubble"
        }
    }

    private func tierTint(_ tier: String) -> Color {
        switch tier {
        case "deny": return GitDecorationColor.deleted
        case "nudge": return MarvinTheme.warning
        default: return MarvinTheme.textMuted
        }
    }

    // MARK: - Sheets

    func dismissSheet(_ f: PracticeFinding) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Dismiss this finding?",
                message: "\(PracticeChoiceWords.sentence(f.title)) It stays quiet until it has been seen in \(f.distinctSessions * 2) sessions, twice as many as now. Your reason is kept with it."
            )
            TextField("Why is this not a problem here?", text: $dismissReason)
                .textFieldStyle(.roundedBorder)
            MarvinSheetFooter {
                Button("Cancel", role: .cancel) { dismissing = nil }
                    .keyboardShortcut(.cancelAction)
                Button("Dismiss") { Task { await dismiss(f, reason: dismissReason); dismissing = nil } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(dismissReason.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .marvinSheet(width: 420)
    }

    func ruleMessageSheet(_ r: PracticeRule) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Edit the rule's message",
                message: "\(PracticeChoiceWords.sentence(r.title)) This is what the assistant reads, so say what to do instead."
            )
            messageEditor($ruleMessage)
            MarvinSheetFooter {
                Button("Cancel", role: .cancel) { editingRule = nil }
                    .keyboardShortcut(.cancelAction)
                Button("Save") { Task { await setRule(r, message: ruleMessage); editingRule = nil } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(ruleMessage.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
            }
        }
        .marvinSheet(width: 460)
    }

    func workingMessageSheet(_ r: PracticeWorkingRule) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Edit the rule's message",
                message: "\(PracticeChoiceWords.sentence(r.title)) MARVIN's own text names the file or the skill it is about. Yours is used word for word, so say what to do. Leave it empty for MARVIN's text."
            )
            messageEditor($ruleMessage)
            MarvinSheetFooter {
                Button("Cancel", role: .cancel) { editingWorking = nil }
                    .keyboardShortcut(.cancelAction)
                Button("Save") { Task { await ask(r, ["message": ruleMessage.trimmingCharacters(in: .whitespacesAndNewlines)]); editingWorking = nil } }
                    .keyboardShortcut(.defaultAction)
            }
        }
        .marvinSheet(width: 460)
    }

    private func messageEditor(_ text: Binding<String>) -> some View {
        TextEditor(text: text)
            .font(MarvinFont.code)
            .hidesIdleScroller()
            .scrollContentBackground(.hidden)
            .padding(MarvinSpace.s)
            // fixed: a text editor in a sheet, or its placeholder
            .frame(height: 120)
            .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).stroke(MarvinTheme.controlBorder, lineWidth: 1))
    }

    var fitSheet: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Fit the score weights",
                message: fit.map {
                    $0.labelled < 8
                        ? "Fewer than 8 findings have an outcome yet, so this ranks by measured cost. It improves as rules confirm or regress."
                        : "The weights that best rank findings by whether they later confirmed, regressed or were dismissed."
                }
            )
            if let fit {
                Grid(alignment: .leading, horizontalSpacing: MarvinSpace.xl, verticalSpacing: MarvinSpace.s) {
                    GridRow {
                        MarvinSectionLabel("Factor")
                        MarvinSectionLabel("Now")
                        MarvinSectionLabel("Proposed")
                    }
                    ForEach([("Recurrence", fit.current.recurrence, fit.weights.recurrence),
                             ("Cost", fit.current.cost, fit.weights.cost),
                             ("Rate", fit.current.rate, fit.weights.rate),
                             ("Reliability", fit.current.reliability, fit.weights.reliability),
                             ("Actionability", fit.current.actionability, fit.weights.actionability)], id: \.0) { row in
                        GridRow {
                            Text(row.0).font(MarvinFont.label)
                            Text(String(format: "%.2f", row.1)).font(MarvinFont.code).foregroundStyle(MarvinTheme.textMuted)
                            Text(String(format: "%.2f", row.2))
                                .font(abs(row.1 - row.2) > 0.005 ? MarvinFont.code.weight(.semibold) : MarvinFont.code)
                                .foregroundStyle(MarvinTheme.textPrimary)
                        }
                    }
                }
                Text("\(fit.method) · \(fit.labelled) of \(fit.samples) findings have an outcome · rank correlation \(String(format: "%.2f → %.2f", fit.rhoBefore, fit.rhoAfter))")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                ProgressView("Fitting…")
                    .controlSize(.small)
            }
            MarvinSheetFooter {
                Button("Close", role: .cancel) { showFit = false }
                    .keyboardShortcut(.cancelAction)
                Button("Apply") { Task { await fitWeights(apply: true); showFit = false } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(fit == nil || busy)
            }
        }
        .marvinSheet(width: 420)
    }

    func draftSheet(findingId: String, rule: PracticeRule?, finding: PracticeFinding? = nil) -> some View {
        let words = PracticeConsent.words(draftText), tier = finding?.tier ?? finding?.recommended
        return         VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Drafted message",
                message: "\(findingId). A read-only model wrote this from the finding's totals, never from a transcript. Edit it, then accept it."
            )
            if let draft {
                messageEditor($draftText)
                // An editor cannot draw what cannot be seen.
                if let note = ActText(draftText).fieldNote { ExactNote(note) }
                if draftText.utf16.count > PracticeConsent.mostUnits {
                    SupervisorNote("\(draftText.utf16.count) of \(PracticeConsent.mostUnits) characters. Shorten it to use it.")
                }
                if let tier { SupervisorNote("As a rule it would be: \(PracticePlace.word(tier))") }
                if !draft.rationale.isEmpty {
                    Text(ActText.visible("Why: \(draft.rationale)"))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let cost = draft.costUsd {
                    Text(String(format: "This draft cost $%.3f", cost))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            } else {
                ProgressView("Asking the model…")
                    .controlSize(.small)
                    // fixed: a text editor in a sheet, or its placeholder
                    .frame(height: 120)
                    .frame(maxWidth: .infinity)
            }
            MarvinSheetFooter {
                Button("Discard", role: .cancel) { draftFor = nil; draftForRule = nil }
                    .keyboardShortcut(.cancelAction)
                if let rule {
                    ConsentButton("Save as Message", for: rule.id) { Task { await setRule(rule, message: draftText); draftForRule = nil } }
                        .keyboardShortcut(.defaultAction).disabled(draft == nil || words == nil || busy)
                } else {
                    ConsentButton("Approve with This Message", for: findingId) {
                        guard let words, let tier else { return }
                        Task { await approveWithMessage(findingId: findingId, tier: tier, message: words); draftFor = nil }
                    }
                    .keyboardShortcut(.defaultAction).disabled(draft == nil || words == nil || tier == nil || busy)
                }
            }
        }
        .marvinSheet(width: 480)
        // `draft` is cleared before the sheet opens, so this asks once.
        .task(id: findingId) { if draft == nil { await requestDraft(findingId: findingId) } }
    }

    private static func relative(_ iso: String) -> String {
        guard let date = ISO8601DateFormatter.flexible.date(from: iso) else { return iso }
        let f = RelativeDateTimeFormatter()
        f.unitsStyle = .abbreviated
        return f.localizedString(for: date, relativeTo: Date())
    }

    private static func day(_ iso: String) -> String {
        guard let date = ISO8601DateFormatter.flexible.date(from: iso) else { return iso }
        return date.formatted(.dateTime.day().month(.wide).locale(Locale(identifier: "en_GB")))
    }

    private static func compact(_ n: Double) -> String {
        if n >= 1_000_000 { return String(format: "%.1fM", n / 1_000_000) }
        if n >= 1_000 { return String(format: "%.1fk", n / 1_000) }
        return n == n.rounded() ? String(Int(n)) : String(format: "%.1f", n)
    }

    // MARK: - Actions

    private func refresh() async {
        guard let projectId else { view = nil; return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.load(projectId: projectId)
            loadError = nil
        } catch {
            loadError = ErrorText.plain(error)
        }
    }

    private func runNow(force: Bool) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.run(projectId: projectId, force: force)
            if let last = view?.lastRun {
                flash("\(last.sessionsRead) session\(last.sessionsRead == 1 ? "" : "s") read · \(last.findingsNew) new · \(last.proposed) proposed")
            }
        } catch { fail(error) }
    }

    /// A rule from a finding at the place the user picked. One for the
    /// project's file is shown as a change of that file next.
    private func approve(_ f: PracticeFinding, at place: PracticePlace) async {
        await approve(f, tier: place.rawValue, global: false)
        guard place == .file, let rule = view?.rules.last(where: { $0.fingerprint == f.id && $0.status == "active" }) else { return }
        await showLine(rule.message, remove: false)
    }

    private func showLine(_ text: String, remove: Bool) async {
        guard let projectId else { return }
        do {
            let line = try await PracticeService.shared.projectLine(projectId: projectId, text: text, file: nil, remove: remove)
            lineFor = LineRequest(text: text, remove: remove, line: line, then: { await refresh() })
        } catch { fail(error) }
    }

    /// Asks first when a change would weaken the review before a commit.
    private func ask(_ r: PracticeWorkingRule, _ change: [String: Any]) async {
        guard let projectId else { return }
        var full = change
        full["id"] = r.id
        do {
            if let warning = try await PracticeService.shared.warning(projectId: projectId, change: full) {
                put(WorkingChange(warning: warning) { await self.change(full, confirmed: true) })
            } else {
                await self.change(full, confirmed: false)
            }
        } catch { fail(error) }
    }

    /// A sheet that is still open would swallow the question: it comes when the sheet is gone.
    private func put(_ question: WorkingChange) {
        if editingRule == nil, editingWorking == nil, draftForRule == nil { ending = question } else { heldQuestion = question }
    }

    private func putHeld() {
        guard let held = heldQuestion else { return }
        heldQuestion = nil
        ending = held
    }

    private func change(_ change: [String: Any], confirmed: Bool) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do { view = try await PracticeService.shared.changeWorking(projectId: projectId, change: change, confirmed: confirmed) }
        catch { fail(error) }
    }

    private func approve(_ f: PracticeFinding, tier: String, global: Bool) async {
        guard let projectId, let shown = f.ruleText else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.approve(projectId: projectId, id: f.id, tier: tier, global: global, shown: shown)
            flash("New rule: \(f.title)")
        } catch { fail(error); await refresh() }  // the text may be another one now
    }

    /// Takes a dismissal or “solved” back (ADR-0114).
    private func undo(_ id: String) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            let back = try await PracticeService.shared.undismiss(projectId: projectId, id: id)
            view = back.view
            flash(back.stillRetired ? "It is back. Its rule stays off; you can switch it on under Rules." : "It is back where it stood")
        } catch { fail(error) }
    }

    private func dismiss(_ f: PracticeFinding, reason: String) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.dismiss(projectId: projectId, id: f.id, reason: reason)
            // A successful mutation used to flash nothing at all, so a silent
            // success and a silent failure looked identical — and the
            // dismissal itself had no reverse anywhere (ADR-0114).
            undoable = f.id
            action = { await undo(f.id) }
            show(PaneNotice(kind: .success, headline: "Dismissed: \(f.title)", detail: "It stays quiet until it recurs in twice as many sessions."))
        } catch { fail(error) }
    }

    private func markFixed(_ f: PracticeFinding, note: String) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.markFixed(projectId: projectId, id: f.id, note: note)
            undoable = f.id
            action = { await undo(f.id) }
            show(PaneNotice(kind: .success, headline: "Solved: \(f.title)", detail: "MARVIN checks the next sessions for it."))
        } catch { fail(error) }
    }

    private func escalate(_ f: PracticeFinding) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.escalate(projectId: projectId, id: f.id)
            flash("The rule is firmer now")
        } catch { fail(error) }
    }

    private func setRule(_ r: PracticeRule, tier: String? = nil, status: String? = nil, global: Bool? = nil, message: String? = nil, confirmed: Bool = false) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.updateRule(
                projectId: projectId, id: r.id, tier: tier, status: status, global: global, message: message, confirmed: confirmed)
        } catch PracticeError.asks(let question) where !confirmed {
            put(WorkingChange(warning: question) { await setRule(r, tier: tier, status: status, global: global, message: message, confirmed: true) })
        } catch { fail(error) }
    }

    private func fitWeights(apply: Bool) async {
        busy = true; defer { busy = false }
        if !apply { fit = nil; showFit = true }
        do {
            let result = try await PracticeService.shared.fitWeights(apply: apply)
            fit = result
            if apply { flash("Weights applied (\(result.method))"); await refresh() }
        } catch { fail(error); showFit = false }
    }

    private func requestDraft(findingId: String) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            let d = try await PracticeService.shared.draft(projectId: projectId, id: findingId)
            draft = d; draftText = d.message
        } catch {
            fail(error)
            draftFor = nil; draftForRule = nil
        }
    }

    private func approveWithMessage(findingId: String, tier: String, message: String) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.approve(projectId: projectId, id: findingId, tier: tier, global: false, shown: message, message: message)
            flash("Rule created")
        } catch { fail(error); await refresh() }
    }

    private func adopt(_ s: PracticeStarterRule) async {
        guard let projectId else { return }
        busy = true; defer { busy = false }
        do {
            view = try await PracticeService.shared.adopt(projectId: projectId, ruleId: s.ruleId)
            flash("Adopted \(s.title). Verification starts now.")
        } catch { fail(error) }
    }

    private func setSchedule(enabled: Bool?, hour: Int?, windowDays: Int? = nil) async {
        do {
            _ = try await PracticeService.shared.updateConfig(enabled: enabled, hour: hour, windowDays: windowDays)
            await refresh()
        } catch { fail(error) }
    }

    private func resetFindings() async {
        guard let projectId else { return }
        busy = true
        defer { busy = false }
        do {
            view = try await PracticeService.shared.resetFindings(projectId: projectId)
            flash("Findings cleared. Run Now re-reads the window.")
        } catch { fail(error) }
    }

    /// Something worked. Says so, and gets out of the way on its own.
    private func flash(_ text: String) {
        undoable = nil
        action = nil
        show(PaneNotice(kind: .success, text: text))
    }

    /// Something failed. Stays until dismissed, because it is the message
    /// that mattered — and carries Retry when there is something to retry.
    private func fail(_ error: Error, retry again: (() async -> Void)? = nil) {
        undoable = nil
        action = again
        show(PaneNotice(kind: .error, text: ErrorText.plain(error)))
    }

    private func show(_ n: PaneNotice) {
        MarvinMotion.with { notice = n }
        guard case .auto(let seconds) = n.dismissal else { return }
        Task {
            try? await Task.sleep(for: .seconds(seconds))
            withAnimation { if notice == n { notice = nil } }
        }
    }
}

/// Layout probe (CLAUDE.md ▸ "Measure before theorising"). Logs the pane's
/// measured size to the unified log without inserting a view, so the next
/// "the pane broke" report can be answered with numbers:
///   log show --last 10m --predicate 'process == "MARVIN" && eventMessage CONTAINS "[pane-probe]"'
@MainActor struct PaneGeometryProbe: ViewModifier {
    let name: String
    func body(content: Content) -> some View {
        if #available(macOS 15.0, *) {
            content.onGeometryChange(for: CGRect.self) { proxy in
                proxy.frame(in: .global)
            } action: { frame in
                NSLog("[pane-probe] %@ origin=(%.0f,%.0f) size=(%.0f,%.0f)", name, frame.origin.x, frame.origin.y, frame.size.width, frame.size.height)
            }
        } else {
            content
        }
    }
}

private extension ISO8601DateFormatter {
    static let flexible: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
}
