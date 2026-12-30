// SupervisorQueueViews — the approved queue (ADR-0133, plan [5.6]).
//
// Two surfaces, one rule: the click on a card is the consent.
//  - `SupervisorQueueCardView`: the approval card a `queue` inbox item draws —
//    the proposed entries with each brief's first lines (approve all, or the
//    ones you tick), the guard command in FULL, or a held entry's two lines.
//  - `SupervisorQueueSection`: the Queue page of the Supervisor workspace —
//    how many tabs may be open and may work, who waits for a place, the order,
//    each hold and why, and the check before a tab opens. The only settings
//    here are yours, and nothing here approves an entry.

import MARVINLogic
import SwiftUI

// MARK: - The card

@MainActor struct SupervisorQueueCardView: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let card: SupervisorQueueCard
    let enabled: Bool
    @State private var selection: SupervisorQueueSelection
    /// Entries whose brief was opened, and the ones that are open now.
    @State private var read: Set<String> = []
    @State private var expanded: Set<String> = []

    init(model: SupervisorModel, item: SupervisorInboxItem, card: SupervisorQueueCard, enabled: Bool) {
        self.model = model; self.item = item; self.card = card; self.enabled = enabled
        _selection = State(initialValue: SupervisorQueueSelection(card: card))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            switch card.kind {
            case "guard": guardBody
            case "hold": holdBody
            default: entriesBody
            }
        }
        .supervisorCard()
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
    }

    private var isOpen: Bool { model.expandedCards.contains(item.shownKey) }
    private var opened: Binding<Bool> {
        Binding(get: { isOpen }, set: { if $0 { model.expandedCards.insert(item.shownKey) } else { model.expandedCards.remove(item.shownKey) } })
    }
    private var unreadIsCut: Bool { ActParts(item.unread).isCut && !isOpen }

    /// The chosen entries whose brief is cut and was not opened yet.
    private var unopened: [String] {
        (card.entries ?? []).filter { selection.contains($0.id) && !read.contains($0.id) && ActText($0.brief).isCut }.map(\.id)
    }

    private func readAll() {
        let ids = unopened
        read.formUnion(ids); expanded.formUnion(ids)
        if !item.unread.isEmpty { opened.wrappedValue = true }
    }

    // The entries: a list you approve once.
    private var entriesBody: some View {
        let entries = card.entries ?? []
        return VStack(alignment: .leading, spacing: 6) {
            Text("Approve \(entries.count) brief\(entries.count == 1 ? "" : "s") as a list. The runtime opens each in a fresh worktree, in this order, as slots free — you are not asked again per tab.")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            ForEach(card.warnings ?? [], id: \.self) { w in
                PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "No scope check", detail: w), onDismiss: nil)
                    .padding(.horizontal, -10)
            }
            ForEach(Array(entries.enumerated()), id: \.element.id) { i, e in
                entryRow(i + 1, e)
            }
            if !selection.orphans.isEmpty {
                Text("\(selection.orphans.joined(separator: ", ")) would wait for an entry you left out — tick that one too.")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.warning)
                    .fixedSize(horizontal: false, vertical: true)
            }
            ExactUnread(parts: item.unread, isOpen: opened)
            WrapLayout(spacing: 6, lineSpacing: 4) {
                if !unopened.isEmpty || unreadIsCut {
                    Button("Read All of It First…", action: readAll)
                        .rowChip(.primary)
                        .help("You can say yes once all of it was on the screen.")
                } else {
                    ConsentButton(selection.buttonTitle, for: item.shownKey) {
                        let a = selection.action
                        Task { await model.act(item, actionId: a.actionId, edits: a.edits) }
                    }
                    .rowChip(.primary)
                    .disabled(!selection.canApprove)
                }
                SupervisorDismissChip(model: model, item: item)
                if model.inFlight.contains(item.id) { ProgressView().controlSize(.mini) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            SupervisorItemRefusal(model: model, item: item)
        }
    }

    private func entryRow(_ n: Int, _ e: SupervisorQueueCard.Entry) -> some View {
        let on = selection.contains(e.id)
        let wider = (e.wider ?? []).sorted(), brief = ActText(e.brief)
        return HStack(alignment: .top, spacing: 6) {
            Toggle(isOn: Binding(get: { on }, set: { _ in selection.toggle(e.id) })) { EmptyView() }
                .toggleStyle(.checkbox)
                .labelsHidden()
                .accessibilityLabel("Approve \(e.title)")
            VStack(alignment: .leading, spacing: 2) {
                Text(ActText.visible("\(n). \(e.title)")).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                ExactText(text: brief, isCode: false, isWhole: expanded.contains(e.id))
                if brief.isCut {
                    Button(expanded.contains(e.id) ? "Show Less" : "Show All") {
                        if expanded.contains(e.id) { expanded.remove(e.id) } else { expanded.insert(e.id); read.insert(e.id) }
                    }
                    .buttonStyle(.link).font(MarvinFont.detail)
                    .accessibilityLabel(expanded.contains(e.id) ? "Show less of \(e.title)" : "Show all of \(e.title)")
                }
                SupervisorNote(SupervisorQueuePresentation.postureLine(e.posture))
                if !wider.isEmpty {
                    HStack(alignment: .firstTextBaseline, spacing: 3) {
                        Image(systemName: "arrow.up.right").font(.system(size: 9, weight: .bold)).foregroundStyle(MarvinTheme.warning)
                            .accessibilityHidden(true)
                        SupervisorNote("Wider than your latest tab: \(wider.map(SupervisorCards.setting).joined(separator: ", "))")
                    }
                }
                if let k = e.kind { SupervisorNote("Kind of work: \(k)") }
                if let after = e.after, !after.isEmpty { SupervisorNote("Waits until \(after.joined(separator: " and ")) is merged.") }
                if let s = e.scopeRef { SupervisorNote("Checked against “\(s.heading)” in \(s.path) before it opens.") }
            }
        }
        .opacity(on ? 1 : 0.55)
    }

    // The guard: the whole command, because that exact text is what you approve.
    private var guardBody: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(card.previous == nil ? "Run this command before each queued tab opens?" : "Replace the guard command?")
                .font(MarvinFont.label.weight(.medium))
            Text("A non-zero exit holds the queue. It runs on your machine, in the project folder, with the project's environment variables and a 30 second limit. The supervisor cannot change it; this click can.")
                .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            ExactAct(parts: guardParts, isOpen: opened, label: "The exact command")
            ExactUnread(parts: item.unread, isOpen: opened)
            SupervisorConsentChips(model: model, item: item, locked: !isOpen && (ActParts(guardParts).isCut || ActParts(item.unread).isCut),
                                   review: { model.expandedCards.insert(item.shownKey) }) {}
        }
    }

    private var guardParts: [SupervisorActPart] {
        [SupervisorActPart("The exact command", card.command ?? "", isCode: true)]
            + (card.previous.map { [SupervisorActPart("Your command now", $0, isCode: true)] } ?? [])
    }

    // A held entry: nothing to approve, two lines to read.
    private var holdBody: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(ActText.visible("“\(card.entryId ?? "")” did not open")).font(MarvinFont.label.weight(.medium))
                .fixedSize(horizontal: false, vertical: true)
            ExactText(text: ActText(card.detail ?? ""), isCode: false)
            ExactUnread(parts: item.unread, isOpen: opened)
            SupervisorDismissChip(model: model, item: item)
            SupervisorItemRefusal(model: model, item: item)
        }
    }
}

// MARK: - Shared by the pages of Work

/// A part of a page that is closed until it is asked for. Nothing moves but the chevron.
@MainActor struct SupervisorFold<Content: View>: View {
    let title: String
    var count: Int? = nil
    @State var open = false
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Button { open.toggle() } label: {
                HStack(spacing: MarvinSpace.s) {
                    Image(systemName: open ? "chevron.down" : "chevron.right")
                        .font(.system(size: 9, weight: .semibold)).frame(width: 10)
                        .accessibilityHidden(true)
                    Text(count.map { "\(title) (\($0))" } ?? title).font(MarvinFont.detail.weight(.semibold))
                    Spacer(minLength: 0)
                }
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(minHeight: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityValue(open ? "expanded" : "collapsed")
            if open { content() }
        }
    }
}

/// One limit: its name, and a menu from 0 to 20. "No limit" where there may be none.
@MainActor struct SupervisorLimitMenu: View {
    let title: String
    let value: Int?
    var allowsNone = true
    let set: (Int?) -> Void

    var body: some View {
        HStack(spacing: MarvinSpace.m) {
            Text(title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            Picker(title, selection: Binding(get: { value }, set: { if $0 != value { set($0) } })) {
                if allowsNone { Text("No limit").tag(Int?.none) }
                ForEach(0...SupervisorQueuePresentation.maxCap, id: \.self) { Text("\($0)").tag(Int?.some($0)) }
            }
            .labelsHidden()
            .controlSize(.small)
            .fixedSize()
        }
    }
}

/// What a sheet says once its card is up. The card is where the user agrees.
@MainActor struct SupervisorCardRaised: View {
    let what: String
    let onClose: () -> Void
    let onShow: () -> Void

    var body: some View {
        SupervisorNote("A card in Needs you shows \(what) in full. Nothing counts until you approve it there.")
        MarvinSheetFooter {
            Button("Close", action: onClose).keyboardShortcut(.cancelAction)
            Button("Show the Card", action: onShow).buttonStyle(.borderedProminent)
        }
    }
}

// MARK: - The workspace's Queue page

@MainActor struct SupervisorQueueSection: View {
    let model: SupervisorModel
    @State private var guardSheet = false
    @State private var guardRaised = false
    /// A wider limit, until the user has said it twice.
    @State private var wider: Wider?
    @State var addsKind = false
    @State private var kind = ""
    @State private var kindLimit: Int? = 1

    private struct Wider {
        let question: String
        let button: String
        let note: String
        let body: (String) -> [String: Any]
    }

    var body: some View {
        SupervisorAnswerView(answer: SupervisorAnswer(model.queue, problem: model.queueProblem), retry: { Task { await model.refreshQueue() } }) { q in
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                places(q)
                queue(q)
                check(q)
            }
        }
        .confirmationDialog(wider?.question ?? "", isPresented: Binding(get: { wider != nil }, set: { if !$0 { wider = nil } })) {
            if let w = wider { Button(w.button) { act(w.body) } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(wider?.note ?? "")
        }
        .sheet(isPresented: $guardSheet) {
            SupervisorGuardSheet(current: model.queue?.guardRef?.command, refusal: model.queueError, raised: guardRaised, onClose: { guardSheet = false },
                                 onShow: { guardSheet = false; SupervisorWorkspace.showOldestItem(model) }) { command in
                await model.queueAct { SupervisorQueuePresentation.proposeGuardBody(projectId: $0, command: command) }
                guardRaised = model.queueError == nil
            }
        }
    }

    private func act(_ body: @escaping (String) -> [String: Any]) { Task { await model.queueAct(body) } }

    // MARK: Places

    private func places(_ q: SupervisorQueueView) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel("Places")
            if let p = q.places {
                Text(p.line).font(MarvinFont.label.weight(.semibold)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if !guardSheet { SupervisorRefusal(why: model.queueError) }
            SupervisorLimitMenu(title: "Open tabs", value: q.cap, allowsNone: false) { n in
                let to = n ?? q.cap
                ask(SupervisorQueuePresentation.capWidens(from: q.cap, to: to), SupervisorQueuePresentation.capQuestion(from: q.cap, to: to), "Allow \(to)",
                    "The queue opens the next tab as soon as there is room.") { SupervisorQueuePresentation.capBody(projectId: $0, cap: to) }
            }
            if q.capLowered != nil {
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    Text(SupervisorQueuePresentation.capLine(q)).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                    Button("Restore My Cap") { act { SupervisorQueuePresentation.restoreCapBody(projectId: $0) } }
                        .rowChip(.neutral)
                        .help("The supervisor lowered it. This puts it back to your number.")
                }
            }
            if let p = q.places {
                SupervisorLimitMenu(title: "Working at once", value: p.limit) { n in
                    limit(from: p.limit, to: n, kind: nil) { SupervisorTabPlaces.workingBody(projectId: $0, limit: n) }
                }
                ForEach(p.kinds) { k in
                    SupervisorLimitMenu(title: "Of these, “\(k.name)”", value: k.limit) { n in
                        limit(from: k.limit, to: n, kind: k.name) { SupervisorTabPlaces.kindBody(projectId: $0, kind: k.name, limit: n) }
                    }
                }
                if addsKind { newKind(p) } else {
                    Button("Limit a Kind of Work…") { addsKind = true }.rowChip(.neutral)
                }
            }
            SupervisorNote(q.places == nil
                ? "Every open tab counts, whoever opened it. The queue never closes one to make room."
                : "Every open tab counts, whoever opened it. A tab takes a working place only while it works; when all are taken, the next one waits in line.")
            if let p = q.places, !p.waiting.isEmpty {
                MarvinSectionLabel("In line").padding(.top, MarvinSpace.xs)
                ForEach(Array(p.waiting.enumerated()), id: \.element) { i, id in
                    let title = SupervisorTabTitle.text(id: id, inbox: model.inbox)
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                        Text("\(i + 1)").font(MarvinFont.detail.monospacedDigit()).foregroundStyle(MarvinTheme.textMuted).frame(width: 14, alignment: .trailing)
                        VStack(alignment: .leading, spacing: 0) {
                            Text(title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
                            TimelineView(.everyMinute) { c in
                                if let since = p.waited(id, now: c.date) { SupervisorNote("Waits \(since)") }
                            }
                        }
                        Spacer(minLength: 0)
                        Button("Open Tab") { model.showTab(id) }.rowChip(.neutral).fixedSize().accessibilityLabel("Open \(title)")
                    }
                }
            }
        }
    }

    private func newKind(_ p: SupervisorTabPlaces) -> some View {
        let problem = p.problem(kind: kind)
        return VStack(alignment: .leading, spacing: MarvinSpace.s) {
            HStack(spacing: MarvinSpace.m) {
                TextField("Kind of work", text: $kind, prompt: Text("tests"))
                    .textFieldStyle(.roundedBorder).labelsHidden().accessibilityLabel("Kind of work")
                Picker("Limit", selection: $kindLimit) {
                    ForEach(0...SupervisorQueuePresentation.maxCap, id: \.self) { Text("\($0)").tag(Int?.some($0)) }
                }
                .labelsHidden().controlSize(.small).fixedSize()
            }
            if let problem, !kind.isEmpty {
                Text(problem).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
            } else {
                SupervisorNote("The supervisor marks a queue entry with one of the kinds you name here.")
            }
            HStack(spacing: MarvinSpace.s) {
                Button("Set the Limit") {
                    let (name, n) = (kind.trimmingCharacters(in: .whitespaces), kindLimit)
                    act { SupervisorTabPlaces.kindBody(projectId: $0, kind: name, limit: n) }
                    kind = ""; addsKind = false
                }
                .rowChip(.neutral)
                .disabled(problem != nil)
                Button("Cancel") { kind = ""; addsKind = false }.rowChip(.neutral)
            }
        }
    }

    private func limit(from old: Int?, to new: Int?, kind: String?, _ body: @escaping (String) -> [String: Any]) {
        ask(SupervisorTabPlaces.widens(from: old, to: new), SupervisorTabPlaces.question(kind: kind, from: old ?? 0, to: new),
            new.map { "Allow \($0)" } ?? "Take the Limit Away", "Tabs in line start as soon as there is a place.", body)
    }

    private func ask(_ asks: Bool, _ question: String, _ button: String, _ note: String, _ body: @escaping (String) -> [String: Any]) {
        if asks { wider = Wider(question: question, button: button, note: note, body: body) } else { act(body) }
    }

    // MARK: The queue

    private func queue(_ q: SupervisorQueueView) -> some View {
        let all = SupervisorQueuePresentation.ordered(q.entries)
        let pending = all.filter { $0.status != "opened" && $0.status != "expired" }
        let past = all.filter { $0.status == "opened" || $0.status == "expired" }
        return VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel("Queue")
            if pending.isEmpty {
                SupervisorNote("Nothing waits. Ask the supervisor for a queue: you approve the list once on its card, and each tab opens as soon as there is room.")
            }
            ForEach(pending) { entryRow($0, q) }
            if !past.isEmpty {
                SupervisorFold(title: "Opened or ended", count: past.count) { ForEach(past) { entryRow($0, q) } }
            }
        }
    }

    private func entryRow(_ e: SupervisorQueueView.Entry, _ q: SupervisorQueueView) -> some View {
        let s = SupervisorQueuePresentation.rowState(e)
        let short = SupervisorQueuePresentation.chip(e)
        return HStack(alignment: .top, spacing: MarvinSpace.m) {
            Text(e.position.map(String.init) ?? "").font(MarvinFont.detail.monospacedDigit()).foregroundStyle(MarvinTheme.textMuted)
                .frame(width: 14, alignment: .trailing)
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                Text(e.title).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                WrapLayout(spacing: 4, lineSpacing: 4) {
                    // A hold is said once, by who holds it.
                    MarvinBadge(text: e.hold == nil ? s.label : short ?? s.label, tint: color(s.tone))
                    if e.hold == nil, let short { MarvinBadge(text: short) }
                    if let k = e.kind { MarvinBadge(text: "Kind: \(k)") }
                }
                if let r = s.reason { SupervisorNote(r.capitalizedStart) }
                Text(e.briefHead).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).lineLimit(2)
                if !e.after.isEmpty { SupervisorNote("Waits until \(e.after.map { id in "“\(q.entries.first { $0.id == id }?.title ?? id)”" }.joined(separator: " and ")) is merged.") }
                if (e.status == "queued" && e.hold != nil) || e.status == "failed" {
                    ConsentButton(e.status == "failed" ? "Try Again" : "Release", for: e.id) { act { SupervisorQueuePresentation.releaseBody(projectId: $0, id: e.id) } }
                        .rowChip(.neutral)
                }
            }
            Spacer(minLength: 0)
            if e.status == "queued" || e.status == "failed" {
                PaneOverflowMenu(label: "\(e.title), options") {
                    Button("Remove from the Queue") { act { SupervisorQueuePresentation.removeBody(projectId: $0, id: e.id) } }
                }
            } else if let id = e.openedSessionId {
                Button("Open Tab") { model.showTab(id) }.rowChip(.neutral).fixedSize()
            }
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(e.title)
        .accessibilityValue([s.label, s.reason].compactMap { $0 }.joined(separator: ". "))
    }

    private func color(_ t: SupervisorQueuePresentation.Tone) -> Color {
        switch t {
        case .needsYou, .held: return MarvinTheme.warning
        case .active: return .accentColor
        case .done, .neutral: return MarvinTheme.textMuted
        }
    }

    // MARK: The check before a tab opens

    private func check(_ q: SupervisorQueueView) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Check before a tab opens")
                Spacer(minLength: 0)
                Button(q.guardRef == nil ? "Set…" : "Change…") {
                    model.queueError = nil
                    guardRaised = false
                    guardSheet = true
                }
                .rowChip(.neutral)
            }
            if let g = q.guardRef { SupervisorRawAct(text: g.command, label: "The exact command") }
            SupervisorNote(q.guardRef == nil ? "None. A tab opens as soon as there is room." : SupervisorQueuePresentation.guardLine(q))
        }
    }
}

/// Type the command; Review raises a card that shows it in full. Nothing is set from this sheet.
@MainActor struct SupervisorGuardSheet: View {
    let current: String?
    var refusal: String? = nil
    var raised = false
    let onClose: () -> Void
    var onShow: () -> Void = {}
    let onReview: (String) async -> Void
    @State private var text = ""
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: current == nil ? "Set the check" : "Change the check",
                symbol: "checkmark.shield",
                message: "This command runs before each queued tab opens. When it fails, the queue waits.")
            if raised {
                SupervisorCardRaised(what: "the command", onClose: onClose, onShow: onShow)
            } else {
                if let current {
                    VStack(alignment: .leading, spacing: MarvinSpace.s) {
                        MarvinSectionLabel("Now")
                        SupervisorRawAct(text: current, label: "The command now")
                    }
                }
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    MarvinSectionLabel(current == nil ? "Command" : "New command")
                    TextEditor(text: $text)
                        .font(MarvinFont.code)
                        .hidesIdleScroller()
                        .frame(height: 72)
                        .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                        .accessibilityLabel("Command")
                }
                SupervisorRefusal(why: refusal)
                MarvinSheetFooter {
                    Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                    Button("Review on a Card") {
                        busy = true
                        Task { await onReview(text); busy = false }
                    }
                    .buttonStyle(.borderedProminent)
                    .disabled(text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || busy)
                }
            }
        }
        .marvinSheet(width: 460)
    }
}
