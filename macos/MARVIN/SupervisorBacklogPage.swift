// SupervisorBacklogPage — the backlog pull (ADR-0139, ADR-0151): whether the
// supervisor starts tabs for backlog items by itself, under which policy, which
// items are ready, and what became of those it took.
//
// Down is one click. Up shows the whole policy that would hold and asks, for
// that click approves its text. The policy is read here and written in its file.

import MARVINLogic
import SwiftUI

extension SupervisorPages {
    static var backlog: SupervisorPageEntry? {
        SupervisorPageEntry(
            summary: { $0.pull.value?.summary },
            needsUser: { $0.pull.value?.error != nil },
            load: { await $0.load(.pull) },
            view: { AnyView(SupervisorBacklogView(model: $0)) })
    }
}

@MainActor struct SupervisorBacklogView: View {
    let model: SupervisorModel
    @State private var items: [BacklogItem] = []
    @State private var refusal: String?
    @State private var sheet: Sheet?

    private enum Sheet: Identifiable {
        case policy(stage: String), ready
        var id: String {
            switch self {
            case .policy(let s): return "policy \(s)"
            case .ready: return "ready"
            }
        }
    }

    var body: some View {
        SupervisorAnswerView(answer: model.pull, retry: { Task { await model.load(.pull) } }) { p in
            VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                state(p)
                ready(p)
                pulled(p)
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    SupervisorNote("A start that was interrupted, and what became of it, is in the log.")
                    Button("Open the Log") { model.show(.log) }.rowChip(.neutral)
                }
            }
        }
        .task(id: model.projectId) { await readItems() }
        .sheet(item: $sheet) { s in
            if let p = model.pull.value {
                switch s {
                case .policy(let stage): SupervisorPullSheet(model: model, policy: p.proposed(stage), first: p.policy.fields.isEmpty, onClose: { sheet = nil })
                case .ready: SupervisorReadySheet(model: model, items: items.filter { i in i.status == "open" && !p.marks.contains { $0.slug == i.id } }, onClose: { sheet = nil })
                }
            }
        }
    }

    private func readItems() async {
        guard !model.offline, let dir = MarvinBridge.shared.projectWorkDir, !dir.isEmpty else { return }
        if let all = try? await BacklogService.shared.fetch(workDir: dir) { items = all }
    }

    /// The item's own title; its file name in words while the list is not read.
    private func title(_ slug: String) -> String { items.first { $0.id == slug }?.title ?? SupervisorLabels.readable(slug) }

    // MARK: Off, in shadow, on

    private func state(_ p: SupervisorPull) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            Picker("Takes work from the backlog", selection: Binding(get: { p.stage }, set: { set($0, p) })) {
                Text("Off").tag("off")
                Text("In shadow").tag("shadow")
                Text("On").tag("on")
            }
            .pickerStyle(.segmented)
            .labelsHidden()
            .controlSize(.small)
            .accessibilityLabel("Takes work from the backlog")
            SupervisorNote(consequence(p.stage))
            SupervisorRefusal(why: refusal)
            if let e = p.error {
                PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "The policy does not count now", detail: e), onDismiss: nil)
                    .padding(.horizontal, -10)
                SupervisorNote("Choose In shadow or On to read it as it is now and approve it again.")
            }
            if p.heldInShadow { SupervisorNote("The policy says On. The supervisor itself is in shadow, so it only says what it would start.") }
            if p.stage != "off" {
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    Text(p.perDay.map { "\(p.today) of \($0) today" } ?? "\(p.today) today")
                        .font(MarvinFont.label.weight(.semibold)).foregroundStyle(MarvinTheme.textPrimary)
                    if let why = SupervisorLabels.why(p.waitingCode, p.waitingReason) {
                        if let short = p.waitingCode.flatMap(SupervisorLabels.refusal) { MarvinBadge(text: short) }
                        SupervisorNote("The next one waits. \(why)")
                    } else if let m = p.opensInMinutes, m > 0 {
                        SupervisorNote("Its hours begin in \(m < 60 ? "\(m) min" : "\(m / 60) h\(m % 60 == 0 ? "" : " \(m % 60) min")").")
                    }
                }
            }
            if !p.policy.fields.isEmpty {
                SupervisorFold(title: "Its policy") { SupervisorPolicyText(policy: p.policy) }
            }
        }
    }

    private func consequence(_ stage: String) -> String {
        switch stage {
        case "on": return "It starts a tab for the next ready item, inside the policy below."
        case "shadow": return "It says which item it would start, and starts nothing."
        default: return "It starts nothing from the backlog."
        }
    }

    private func set(_ stage: String, _ p: SupervisorPull) {
        guard stage != p.stage else { return }
        if SupervisorPull.widens(from: p.stage, to: stage) { sheet = .policy(stage: stage); return }
        act { stage == "off" ? SupervisorPull.offBody(projectId: $0) : SupervisorPull.setBody(projectId: $0, policy: p.proposed(stage)) }
    }

    private func act(_ body: @escaping (String) -> [String: Any]) { Task { refusal = await model.change(.pull, body) } }

    // MARK: Ready

    private func ready(_ p: SupervisorPull) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Ready to start")
                Spacer(minLength: 0)
                Button("Mark Ready…") { sheet = .ready; Task { await readItems() } }
                    .rowChip(.neutral)
                    .disabled(p.stage == "off")
                    .help(p.stage == "off" ? "Turn it on or in shadow first." : "Choose an open backlog item it may start.")
            }
            if p.marks.isEmpty { SupervisorNote("No item is marked ready. It starts only items that are.") }
            ForEach(p.marks) { m in
                HStack(alignment: .top, spacing: MarvinSpace.m) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title(m.slug)).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
                        SupervisorNote([m.marker, m.at.map { SupervisorDates.moment($0) }].compactMap { $0 }.joined(separator: " · "))
                        if let r = m.reason { SupervisorNote(r) }
                    }
                    Spacer(minLength: 0)
                    Button("Not Ready") { act { SupervisorPull.unreadyBody(projectId: $0, slug: m.slug) } }
                        .rowChip(.neutral).fixedSize()
                        .accessibilityLabel("\(title(m.slug)): not ready")
                }
            }
        }
    }

    // MARK: What it took

    private func pulled(_ p: SupervisorPull) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel("What it took")
            if p.pulls.isEmpty { SupervisorNote("Nothing yet.") }
            ForEach(p.pulls) { r in
                HStack(alignment: .top, spacing: MarvinSpace.m) {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(title(r.slug)).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
                        SupervisorNote([r.outcome, r.at.map { SupervisorDates.moment($0) }, r.sessionId.map { "in “\(SupervisorTabTitle.text(id: $0, inbox: model.inbox))”" }]
                            .compactMap { $0 }.joined(separator: " · "))
                        if let w = r.why { SupervisorNote(w.capitalizedStart) }
                    }
                    Spacer(minLength: 0)
                    if let id = r.sessionId, r.stage == "open" || r.stage == "opening" {
                        Button("Open Tab") { model.showTab(id) }.rowChip(.neutral).fixedSize()
                    }
                }
            }
        }
    }
}

/// The policy in words, and under them its exact text.
@MainActor struct SupervisorPolicyText: View {
    let policy: SupervisorJSON

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            ForEach(SupervisorPull.lines(policy), id: \.self) { line in
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                    Text("•").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).accessibilityHidden(true)
                    Text(line).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
                }
            }
            SupervisorRawAct(text: policy.prettyText, label: "The exact policy")
        }
    }
}

/// Up: the text that would hold, and the click that approves it.
@MainActor struct SupervisorPullSheet: View {
    let model: SupervisorModel
    let policy: SupervisorJSON
    /// No policy was written yet: this one is MARVIN's smallest.
    let first: Bool
    let onClose: () -> Void
    @State private var busy = false
    @State private var refusal: String?

    private var on: Bool { policy["stage"].text == "on" }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: on ? "Let it start tabs for backlog items?" : "Try it in shadow?", symbol: "tray.and.arrow.down",
                              message: on ? "It opens a tab for each ready item without asking you again, as far as this policy goes."
                                          : "It says which item it would start, and starts nothing.")
            if first { SupervisorNote("There is no policy yet. This is the smallest one; you can change the file later and approve it again.") }
            SupervisorPolicyText(policy: policy)
            SupervisorStaysYours()
            SupervisorRefusal(why: refusal)
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                Button(on ? "Approve and Turn On" : "Approve in Shadow") {
                    busy = true
                    Task {
                        refusal = await model.change(.pull) { SupervisorPull.setBody(projectId: $0, policy: policy) }
                        busy = false
                        if refusal == nil { onClose() }
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(busy)
            }
        }
        .marvinSheet(width: 460)
    }
}

/// Choose an open item. The engine says what it still needs before a tab can start with it.
@MainActor struct SupervisorReadySheet: View {
    let model: SupervisorModel
    let items: [BacklogItem]
    let onClose: () -> Void
    @State private var search = ""
    @State var picked: String?
    @State private var busy = false
    @State private var refusal: String?

    private var shown: [BacklogItem] {
        let q = search.trimmingCharacters(in: .whitespaces)
        return q.isEmpty ? items : items.filter { $0.title.localizedCaseInsensitiveContains(q) || $0.id.localizedCaseInsensitiveContains(q) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: "Mark an item ready", symbol: "checkmark.circle",
                              message: "The supervisor may start a tab for it. The item says why, where, how to verify it and what is out of scope.")
            if items.isEmpty {
                SupervisorNote("The backlog has no other open item.")
            } else {
                TextField("Search", text: $search, prompt: Text("Search the open items")).textFieldStyle(.roundedBorder).labelsHidden()
                    .accessibilityLabel("Search the open items")
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        ForEach(shown) { row($0) }
                        if shown.isEmpty { SupervisorNote("No open item has these words.").padding(MarvinSpace.s) }
                    }
                }
                .frame(height: 220)
            }
            SupervisorRefusal(why: refusal)
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                Button("Mark Ready") {
                    guard let slug = picked else { return }
                    busy = true
                    Task {
                        refusal = await model.change(.pull) { SupervisorPull.readyBody(projectId: $0, slug: slug) }
                        busy = false
                        if refusal == nil { onClose() }
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(picked == nil || busy)
            }
        }
        .marvinSheet(width: 460)
    }

    private func row(_ i: BacklogItem) -> some View {
        let on = picked == i.id
        return Button { picked = i.id; refusal = nil } label: {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                Image(systemName: on ? "largecircle.fill.circle" : "circle").font(.system(size: 11))
                    .foregroundStyle(on ? Color.accentColor : MarvinTheme.textMuted).accessibilityHidden(true)
                Text(i.title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).lineLimit(2).multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, MarvinSpace.s).padding(.vertical, MarvinSpace.xs)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous).fill(on ? MarvinTheme.rowSelected : .clear))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}
