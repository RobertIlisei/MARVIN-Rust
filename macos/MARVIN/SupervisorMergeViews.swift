// SupervisorMergeViews — the standing merge authorisation (ADR-0134, plan [6.6]).
//
// Three surfaces, one rule: the click on the card is the consent.
//  - `SupervisorMergeCardView`: the card a `queue` item of kind `merge` draws —
//    the target and the gate command in FULL, the holds with their time zone,
//    the validity. Approving it is the only thing that creates the authorisation.
//  - `SupervisorMergeStrip`: one line above the inspector for as long as there
//    is an authorisation — when it expires, and Revoke; with several targets
//    it names their number and asks before it ends them all.
//  - `SupervisorMergeSection`: the Merge page — a block for each target, one
//    that fails its own test first, with its terms and its branches, each hold
//    and who placed it, and the user's own acts (ADR-0153).

import MARVINLogic
import SwiftUI

// MARK: - The card

@MainActor struct SupervisorMergeCardView: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let card: SupervisorQueueCard
    let enabled: Bool

    private var parts: [SupervisorActPart] { SupervisorMergePresentation.cardParts(card) }
    private var untold: [String] { SupervisorMergePresentation.untold(card) }
    private var isOpen: Bool { model.expandedCards.contains(item.shownKey) }
    private var opened: Binding<Bool> {
        Binding(get: { isOpen }, set: { if $0 { model.expandedCards.insert(item.shownKey) } else { model.expandedCards.remove(item.shownKey) } })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            SupervisorCardHead(symbol: "arrow.triangle.merge", title: card.replaces == nil ? "Start a standing merge?" : "Replace the standing merge?", enabled: enabled)
            ForEach(SupervisorMergePresentation.cardLines(card), id: \.self) { SupervisorNote($0) }
            // The click is for these texts.
            ExactAct(parts: parts, isOpen: opened, label: "What it runs")
            ExactUnread(parts: item.unread, isOpen: opened)
            if untold.isEmpty {
                SupervisorConsentChips(model: model, item: item, locked: !isOpen && (ActParts(parts).isCut || ActParts(item.unread).isCut),
                                       review: { model.expandedCards.insert(item.shownKey) }) {}
            } else {
                Text("The text of \(untold.joined(separator: ", ")) is not on this card, so it cannot be approved here.")
                    .font(MarvinFont.detail.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                SupervisorDismissChip(model: model, item: item)
            }
        }
        .supervisorCard()
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
    }
}

// MARK: - The always-visible line

@MainActor struct SupervisorMergeStrip: View {
    let model: SupervisorModel
    @State private var asks = false

    var body: some View {
        let question = model.merge.flatMap(SupervisorMergePresentation.revokeQuestion)
        HStack(spacing: 8) {
            Text(SupervisorMergePresentation.stripLine(model.merge))
                .font(MarvinFont.detail)
                .foregroundStyle(model.merge?.targets.contains(where: \.stands) == true ? MarvinTheme.textPrimary : MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            if model.merge?.authorisation != nil {
                Button(question == nil ? "Revoke" : "Revoke All…") { if question == nil { revoke() } else { asks = true } }
                    .rowChip(.neutral)
                    .fixedSize()
                    .help("Ends the standing merge now. A test that runs is stopped and nothing moves.")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityElement(children: .contain)
        .confirmationDialog(question ?? "", isPresented: $asks) {
            Button("Revoke All", role: .destructive, action: revoke)
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Nothing merges without your click after that. One target alone can be revoked on the Merge page.")
        }
    }

    private func revoke() { Task { await model.mergeAct { SupervisorMergePresentation.revokeBody(projectId: $0) } } }
}

// MARK: - The workspace's Merge page

@MainActor struct SupervisorMergeSection: View {
    let model: SupervisorModel
    @State private var sheet: Sheet?

    /// Set up a target, or change one.
    private struct Sheet: Identifiable {
        let target: SupervisorMergeTarget?
        var id: String { target?.target ?? "" }
    }

    var body: some View {
        SupervisorAnswerView(answer: SupervisorAnswer(model.merge, problem: model.mergeProblem), retry: { Task { await model.refreshMerge() } }) { m in
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                if sheet == nil { SupervisorRefusal(why: model.mergeError) }
                now(m)
                if m.targets.isEmpty { none(m) }
                ForEach(m.blocks) { t in
                    SupervisorMergeBlock(target: t, view: m, alone: m.targets.count == 1, act: act, change: { open(t) })
                }
                loose(m)
                if m.knowsTargets, !m.targets.isEmpty {
                    Button("Add a Target…") { open(nil) }.rowChip(.neutral)
                }
            }
        }
        .sheet(item: $sheet) { s in
            SupervisorMergeSheet(replacing: s.target != nil || (model.merge?.knowsTargets == false && model.merge?.authorisation != nil), changing: s.target,
                                 knowsTargets: model.merge?.knowsTargets ?? false, refusal: model.mergeError, raised: model.mergeCardRaised,
                                 onClose: { sheet = nil }, onShow: { sheet = nil; SupervisorWorkspace.showOldestItem(model) }) { body in
                await model.mergeAct(body, raisesCard: true)
            }
        }
    }

    private func act(_ body: @escaping (String) -> [String: Any]) { Task { await model.mergeAct(body) } }

    private func open(_ t: SupervisorMergeTarget?) {
        model.mergeError = nil
        model.mergeCardRaised = false
        sheet = Sheet(target: t)
    }

    /// What it does this minute, and the one thing that may stand in its way.
    @ViewBuilder private func now(_ m: SupervisorMergeView) -> some View {
        if m.running != nil || SupervisorMergePresentation.waitingForCheckout(m) != nil {
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                if let r = m.running {
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                        Image(systemName: "circle.dotted").font(.system(size: 11, weight: .semibold)).accessibilityHidden(true)
                        Text(SupervisorMergePresentation.runningLine(r)).font(MarvinFont.detail.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(MarvinTheme.onWash(.accentColor))
                }
                if let w = SupervisorMergePresentation.waitingForCheckout(m) {
                    PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "Your own files are in the way", detail: w.reason), actionTitle: "Try Again",
                                    onAction: { act { SupervisorMergePresentation.retryBody(projectId: $0) } })
                        .padding(.horizontal, -10)
                }
            }
        }
    }

    private func none(_ m: SupervisorMergeView) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Text(SupervisorMergePresentation.statusLine(m)).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            SupervisorNote("With it, finished tab branches merge into one local branch, each only after your test passes. Nothing is pushed.")
            Button("Set Up…") { open(nil) }.rowChip(.primary)
        }
    }

    @ViewBuilder private func loose(_ m: SupervisorMergeView) -> some View {
        if !m.loose.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel(m.targets.isEmpty ? "Earlier" : "Of no target now")
                SupervisorMergeBranches(branches: m.loose, view: m, act: act)
            }
        }
    }
}

/// One target: how it stands, its terms, its branches.
@MainActor struct SupervisorMergeBlock: View {
    let target: SupervisorMergeTarget
    let view: SupervisorMergeView
    /// The only one: its terms are open.
    let alone: Bool
    let act: (@escaping (String) -> [String: Any]) -> Void
    let change: () -> Void

    private var t: SupervisorMergeTarget { target }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            SupervisorRightRow(title: "Into \(t.target)",
                               line: SupervisorMergePresentation.targetLine(t),
                               tone: t.red != nil ? .wrong : t.stands ? .on : .waits) {
                PaneOverflowMenu(label: "Into \(t.target), options") {
                    Button(t.stands ? "Change…" : "Approve Again…", action: change)
                    Button("Try Again Now") { act { SupervisorMergePresentation.retryBody(projectId: $0) } }
                    Divider()
                    Button("Revoke") { act { SupervisorMergePresentation.revokeBody(projectId: $0, target: view.knowsTargets ? t.target : nil) } }
                }
            }
            if let r = t.red {
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "\(t.target) fails its own test",
                                                       detail: [r.reason, r.at.map { SupervisorDates.moment($0) }].compactMap { $0 }.joined(separator: " · ")),
                                    actionTitle: "Try Again", onAction: { act { SupervisorMergePresentation.retryBody(projectId: $0) } })
                        .padding(.horizontal, -10)
                    SupervisorNote(view.knowsTargets
                        ? "No branch is blamed for it. A branch that repairs it still merges when it passes; put that one first."
                        : "No branch is blamed for it.")
                    if let report = r.report { SupervisorFold(title: "What the test said") { SupervisorRawAct(text: report, label: "The end of the test's output") } }
                }
            }
            ForEach(t.putAside) { s in
                PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "A conflict script was put aside until you approve it again",
                                                   detail: "\(s.path): \(s.stopped ?? "")"),
                                actionTitle: "Approve Again…", onAction: change)
                    .padding(.horizontal, -10)
            }
            SupervisorFold(title: "Its terms", open: alone) { terms }
            SupervisorMergeBranches(branches: view.branches(of: t.target), view: view, act: act)
        }
    }

    @ViewBuilder private var terms: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            SupervisorNote("This must pass first, within \(t.timeoutSeconds / 60) min:")
            SupervisorRawAct(text: t.gate, label: "The test, exactly")
            if view.knowsTargets { SupervisorNote(SupervisorMergePresentation.groupLine(t.group)) }
            if let c = t.culprit {
                SupervisorNote("When a group fails, this command says which branch to test alone:")
                SupervisorRawAct(text: c, label: "The command that names a branch")
            }
            if !t.takes.isEmpty { SupervisorNote(SupervisorMergePresentation.takesLine(t.takes)) }
            if !t.carries.isEmpty { SupervisorNote(SupervisorMergePresentation.carriesLine(t.carries, into: t.target)) }
            ForEach(t.holds, id: \.pathGlob) { SupervisorNote("Merges \(SupervisorMergePresentation.ruleLine($0, timeZone: t.timeZone)).") }
            ForEach(t.scripts) { s in
                SupervisorNote(SupervisorMergePresentation.scriptLine(s.path, files: s.files) + (s.stopped == nil ? "" : " Not now: it was put aside."))
            }
        }
    }
}

/// The branches of one target: what goes on or waits, then what is merged behind its number.
@MainActor struct SupervisorMergeBranches: View {
    let branches: [SupervisorMergeView.Branch]
    let view: SupervisorMergeView
    let act: (@escaping (String) -> [String: Any]) -> Void

    var body: some View {
        let merged = branches.filter { $0.status == "merged" }
        let open = branches.filter { $0.status != "merged" }
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            if open.isEmpty { SupervisorNote(merged.isEmpty ? "No finished branch yet." : "No branch waits.") }
            ForEach(open) { b in
                SupervisorMergeBranchRow(branch: b, first: view.priority.contains(b.branch), hold: view.holds.first { $0.branch == b.branch },
                                         orders: view.knowsTargets, act: act)
            }
            if !merged.isEmpty {
                SupervisorFold(title: "Merged", count: merged.count) {
                    ForEach(merged) { SupervisorMergeBranchRow(branch: $0, first: false, hold: nil, orders: false, act: act) }
                }
            }
        }
    }
}

@MainActor struct SupervisorMergeBranchRow: View {
    let branch: SupervisorMergeView.Branch
    /// The user put it before all others.
    let first: Bool
    let hold: SupervisorMergeView.BranchHold?
    /// The engine takes an order of the user's.
    let orders: Bool
    let act: (@escaping (String) -> [String: Any]) -> Void

    var body: some View {
        let b = branch
        let s = SupervisorMergePresentation.rowState(b)
        let short = SupervisorMergePresentation.chip(b)
        let facts = SupervisorMergePresentation.factsLine(b)
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            HStack(spacing: MarvinSpace.s) {
                Text(b.branch).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1).truncationMode(.middle).help(b.branch)
                Spacer(minLength: 0)
                if orders {
                    PaneOverflowMenu(label: "\(b.branch), options") {
                        Button(first ? "Not First" : "Put First") { act { SupervisorMergePresentation.priorityBody(projectId: $0, branch: b.branch, on: !first) } }
                    }
                }
            }
            WrapLayout(spacing: 4, lineSpacing: 4) {
                // A hold is said once, by who holds it.
                MarvinBadge(text: hold == nil ? s.label : "Held by \(SupervisorLabels.person(hold?.by))", tint: color(s.tone))
                if hold == nil, let short { MarvinBadge(text: short) }
                if first { MarvinBadge(text: "First", tint: .accentColor) }
            }
            SupervisorNote(hold?.reason.capitalizedStart ?? s.reason)
            if let h = hold {
                ConsentButton("Release", for: h.branch) { act { SupervisorMergePresentation.releaseHoldBody(projectId: $0, branch: h.branch) } }.rowChip(.neutral)
            }
            if !facts.isEmpty || b.report != nil {
                SupervisorFold(title: "Details") {
                    if !facts.isEmpty { SupervisorNote(facts) }
                    if let r = b.report { SupervisorRawAct(text: r, label: "The report") }
                }
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(b.branch)
        .accessibilityValue("\(s.label). \(s.reason)")
    }

    private func color(_ t: SupervisorMergePresentation.Tone) -> Color {
        switch t {
        case .needsYou, .held: return MarvinTheme.warning
        case .active: return .accentColor
        case .done: return MarvinTheme.success
        case .neutral: return MarvinTheme.textMuted
        }
    }
}

// MARK: - The sheet

/// Type the target and the test; Review raises a card that shows them in full. Nothing is authorised from this sheet.
@MainActor struct SupervisorMergeSheet: View {
    let replacing: Bool
    /// The target whose terms are changed. All of them go into the new card, so none is lost.
    let changing: SupervisorMergeTarget?
    let knowsTargets: Bool
    let refusal: String?
    let raised: Bool
    let onClose: () -> Void
    let onShow: () -> Void
    let onReview: (@escaping (String) -> [String: Any]) async -> Void
    @State private var target: String
    @State private var gate: String
    @State private var holdsText: String
    @State private var validDays = SupervisorMergePresentation.defaultValidDays
    @State private var timeoutMinutes: Int
    @State private var group: Int
    @State private var culprit: String
    @State private var takes: String
    @State private var carries: String
    @State private var scriptsText: String
    @State private var more: Bool
    @State private var busy = false

    init(replacing: Bool, changing: SupervisorMergeTarget? = nil, knowsTargets: Bool = false, refusal: String? = nil, raised: Bool = false,
         onClose: @escaping () -> Void, onShow: @escaping () -> Void = {}, onReview: @escaping (@escaping (String) -> [String: Any]) async -> Void) {
        self.replacing = replacing; self.changing = changing; self.knowsTargets = knowsTargets; self.refusal = refusal; self.raised = raised
        self.onClose = onClose; self.onShow = onShow; self.onReview = onReview
        let o = changing.map(SupervisorMergeOptions.init) ?? SupervisorMergeOptions()
        _target = State(initialValue: changing?.target ?? "")
        _gate = State(initialValue: changing?.gate ?? "")
        _holdsText = State(initialValue: (changing?.holds ?? []).map { "\($0.pathGlob) | \($0.window.from)-\($0.window.to)" }.joined(separator: "\n"))
        _timeoutMinutes = State(initialValue: changing.map { max(1, $0.timeoutSeconds / 60) } ?? SupervisorMergePresentation.defaultTimeoutMinutes)
        _group = State(initialValue: o.group)
        _culprit = State(initialValue: o.culprit)
        _takes = State(initialValue: o.takes.joined(separator: ", "))
        _carries = State(initialValue: o.carries.joined(separator: ", "))
        _scriptsText = State(initialValue: SupervisorMergePresentation.scriptsText(o.scripts))
        _more = State(initialValue: o != SupervisorMergeOptions() || changing?.holds.isEmpty == false)
    }

    private var parsed: SupervisorMergePresentation.HoldParse { SupervisorMergePresentation.parseHolds(holdsText) }
    private var scripts: SupervisorMergePresentation.ScriptParse { SupervisorMergePresentation.parseScripts(scriptsText) }
    private var error: String? {
        SupervisorMergePresentation.formError(target: target, gate: gate, validDays: validDays, timeoutMinutes: timeoutMinutes)
            ?? parsed.error ?? scripts.error
            ?? SupervisorMergePresentation.namesProblem(takes, target: target) ?? SupervisorMergePresentation.namesProblem(carries, target: target)
    }
    private var options: SupervisorMergeOptions {
        SupervisorMergeOptions(group: group, culprit: culprit, takes: SupervisorMergePresentation.names(takes), carries: SupervisorMergePresentation.names(carries),
                               scripts: scripts.scripts)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: changing.map { "Change the merge into \($0.target)" } ?? (replacing ? "Replace the standing merge" : "Set up a standing merge"),
                symbol: "arrow.triangle.merge",
                message: "Finished tab branches merge into a local branch, each only after your test passes in a scratch copy. Nothing is pushed.")
            if raised {
                SupervisorCardRaised(what: "every term", onClose: onClose, onShow: onShow)
            } else {
                form
            }
        }
        .marvinSheet(width: 460)
    }

    @ViewBuilder private var form: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            field("Into") {
                TextField("Branch", text: $target, prompt: Text("integration")).textFieldStyle(.roundedBorder).labelsHidden()
                    .accessibilityLabel("Branch to merge into").disabled(changing != nil)
            }
            field("Test") { editor($gate, height: 56, label: "Test command") }
            field("Time limit") {
                Stepper("\(timeoutMinutes) min", value: $timeoutMinutes, in: SupervisorMergePresentation.minTimeoutMinutes...SupervisorMergePresentation.maxTimeoutMinutes, step: 15)
                    .font(MarvinFont.label)
            }
            field("Valid for") {
                Stepper("\(validDays) day\(validDays == 1 ? "" : "s")", value: $validDays, in: 1...SupervisorMergePresentation.maxValidDays).font(MarvinFont.label)
            }
        }
        Button(more ? "Fewer Options" : "More Options") { more.toggle() }.buttonStyle(.link).font(MarvinFont.label)
        if more { extra }
        if let e = error, !(target.isEmpty && gate.isEmpty) {
            Text(e).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
        }
        SupervisorRefusal(why: refusal)
        MarvinSheetFooter {
            Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
            Button("Review on a Card") {
                busy = true
                let (t, g, d, m, h, o) = (target, gate, validDays, timeoutMinutes, parsed.holds, options)
                Task {
                    await onReview { SupervisorMergePresentation.proposeBody(projectId: $0, target: t, gate: g, validDays: d, timeoutMinutes: m, holds: h, options: o) }
                    busy = false
                }
            }
            .buttonStyle(.borderedProminent)
            .disabled(error != nil || busy)
        }
    }

    private var extra: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            if knowsTargets {
                field("Together", SupervisorMergePresentation.groupLine(group)) {
                    Stepper("\(group) branch\(group == 1 ? "" : "es")", value: $group, in: 1...SupervisorMergePresentation.maxGroup).font(MarvinFont.label)
                }
                field("Suspect", "Optional. When a group fails, this command says which branch to test alone. Without it the group is halved.") {
                    TextField("Command", text: $culprit).textFieldStyle(.roundedBorder).labelsHidden().font(MarvinFont.codeSmall)
                        .accessibilityLabel("Command that names the branch to test alone")
                }
                field("Also takes", "Finished tabs cut from these branches come here too. Separate with commas.") {
                    TextField("Branches", text: $takes).textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("Also takes tabs cut from")
                }
                field("Brings in", "These branches are merged into it too.") {
                    TextField("Branches", text: $carries).textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("Branches it brings in")
                }
                field("Scripts", "One a line: a committed script, a bar, the files it may settle in a conflict. Like tools/fix-log.sh | CHANGELOG.md") {
                    editor($scriptsText, height: 44, label: "Conflict scripts")
                }
            }
            field("Hours", "One a line: a path, a bar, the hours in which it may merge. Like scripts/** | 21:00-07:00") { editor($holdsText, height: 44, label: "Hours for paths") }
        }
    }

    private func field(_ name: String, _ note: String? = nil, @ViewBuilder _ control: () -> some View) -> some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Text(name).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).frame(width: 76, alignment: .trailing).padding(.top, 3)
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                control()
                if let note { SupervisorNote(note) }
            }
            Spacer(minLength: 0)
        }
    }

    private func editor(_ text: Binding<String>, height: CGFloat, label: String) -> some View {
        TextEditor(text: text)
            .font(MarvinFont.code).hidesIdleScroller().frame(height: height)
            .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
            .accessibilityLabel(label)
    }
}
