// SupervisorRightsView — what the supervisor may do (ADR-0127, ADR-0151).
//
// Narrowing is one click. Whatever widens goes over a card in Needs you, or,
// where the engine raises none, over one question here. Every line says what
// the right is worth now, and what stays the user's stands under them.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorRightsView: View {
    let model: SupervisorModel
    @State private var sheet: SupervisorRightsSheet?
    @State private var refusal: String?
    /// The level of new tabs, or the switch, that waits for the user's word.
    @State private var widerLevel: String?
    @State private var widerSwitch: String?

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            decides
            onItsOwn
            newTabs
        }
        .sheet(item: $sheet) { s in
            switch s {
            case .mandate(let draft, let changing, let program):
                if let view = model.mandates.value {
                    SupervisorMandateSheet(model: model, view: view, draft: draft, changing: changing, forProgram: program || changing?.program != nil, onClose: { sheet = nil })
                }
            case .grant:
                SupervisorGrantSheet(model: model, tabs: SupervisorGrantSheet.openTabs(model), maxHours: model.grants.value?.maxHours ?? 24,
                                     onClose: { sheet = nil })
            }
        }
    }

    // MARK: Decides for you

    private var decides: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Decides for you")
                Spacer(minLength: 0)
                if model.mandates.value != nil {
                    PaneOverflowMenu(label: "Rights, more") {
                        Button("Allow One Act Once…") { sheet = .grant }
                        Button("Let Another Program Decide…") { giveToProgram() }
                            .disabled(model.mandates.value?.forPrograms.isEmpty != false)
                    }
                }
            }
            SupervisorAnswerView(answer: model.mandates, retry: { Task { await model.refresh(.rights) } }) { view in
                SupervisorRefusal(why: refusal)
                if let first = view.suggestion {
                    suggestion(first, view)
                } else {
                    ForEach(view.forSupervisor) { row($0, view) }
                }
                Button("Give a Mandate…") { sheet = .mandate(SupervisorMandateDraft(category: view.categories.first?.id ?? "questions", view: view), changing: nil) }
                    .rowChip(view.suggestion == nil ? .primary : .neutral)
                    .disabled(view.categories.isEmpty)
                    .padding(.top, MarvinSpace.xs)
                once
                if !view.programs.isEmpty {
                    MarvinSectionLabel("Other programs").padding(.top, MarvinSpace.s)
                    SupervisorNote("They act with MARVIN's token, as far as you let them. Their acts are marked External in Today.")
                    ForEach(view.programs) { row($0, view) }
                }
                SupervisorStaysYours().padding(.top, MarvinSpace.xs)
            }
        }
    }

    private func suggestion(_ c: SupervisorMandateCategory, _ view: SupervisorMandates) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            Text("Try “\(c.label)” in shadow")
                .font(MarvinFont.label.weight(.semibold))
                .foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            SupervisorNote("It says what it would answer, and does nothing. After 20 answers of yours you see how often it would have done the same.")
            Button("Set It Up…") { sheet = .mandate(SupervisorMandateDraft(category: c.id, view: view), changing: nil) }
                .rowChip(.primary)
        }
        .padding(MarvinSpace.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous).fill(MarvinTheme.elevated))
    }

    private func row(_ m: SupervisorMandate, _ view: SupervisorMandates) -> some View {
        let c = view.category(m.category)
        let ready = m.isActive && !m.on && c?.isProven == true
        return VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            SupervisorRightRow(title: m.program.map { "\($0): \(m.label)" } ?? m.label, line: m.line(),
                               tone: !m.isActive ? .wrong : (m.on ? .on : .waits),
                               detail: m.isActive && m.program == nil ? c?.agreementLine : nil) {
                PaneOverflowMenu(label: "\(m.label), options") {
                    Button(m.isActive ? "Change…" : "Give Again…") { sheet = .mandate(draft(m, view), changing: m.isActive ? m : nil) }
                    if m.isActive && m.on && m.program == nil {
                        Button("Back to Shadow") {
                            var d = SupervisorMandateDraft(m)
                            d.on = false
                            narrow { d.narrowBody(projectId: $0, from: m) }
                        }
                    }
                    Divider()
                    Button("Withdraw") { narrow { SupervisorMandateDraft.withdrawBody(projectId: $0, id: m.id) } }
                }
            }
            if ready {
                Button("Turn On…") {
                    var d = SupervisorMandateDraft(m)
                    d.on = true
                    sheet = .mandate(d, changing: m)
                }
                .rowChip(.neutral)
                .padding(.leading, 22)
            }
        }
        // The one that a line of the log led to.
        .background {
            if model.shownMandate == m.id { RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).fill(MarvinTheme.rowSelected).padding(.horizontal, -6) }
        }
        .accessibilityAddTraits(model.shownMandate == m.id ? .isSelected : [])
    }

    /// One that no longer counts is given anew, with the same terms and a new end.
    private func draft(_ m: SupervisorMandate, _ view: SupervisorMandates) -> SupervisorMandateDraft {
        var d = SupervisorMandateDraft(m)
        if !m.isActive { d.expiresAt = SupervisorMandateDraft(category: m.category, view: view).expiresAt }
        return d
    }

    @ViewBuilder private var once: some View {
        let open = model.grants.value?.open ?? []
        if !open.isEmpty {
            MarvinSectionLabel("Allowed once").padding(.top, MarvinSpace.s)
            ForEach(open) { g in
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    SupervisorRightRow(title: g.tabTitle ?? tab(g.sessionId) ?? "A tab", line: g.line(),
                                       tone: g.state == "waiting" ? .waits : .wrong) {
                        Button("Withdraw") {
                            act(.grants) { SupervisorGrants.withdrawBody(projectId: $0, id: g.id) }
                        }
                        .rowChip(.neutral)
                        .fixedSize()
                    }
                    SupervisorRawAct(act: g.act, tab: g.sessionId, title: { id in (id == g.sessionId ? g.tabTitle : nil) ?? SupervisorTabTitle.known(id: id, inbox: model.inbox) }).padding(.leading, 22)
                }
            }
        }
    }

    private func tab(_ id: String?) -> String? {
        id.flatMap { SupervisorTabTitle.known(id: $0, inbox: model.inbox) }
    }

    private func giveToProgram() {
        guard let view = model.mandates.value, let c = view.forPrograms.first else { return }
        // A program has no shadow and no tabs of its own: it is on, for every tab.
        var d = SupervisorMandateDraft(category: c, view: view)
        d.on = true
        d.tabs = "all"
        sheet = .mandate(d, changing: nil, program: true)
    }

    private func narrow(_ body: @escaping (String) -> [String: Any]) { act(.mandates, body) }

    private func act(_ route: SupervisorRoute, _ body: @escaping (String) -> [String: Any]) {
        Task { refusal = await model.change(route, body) }
    }

    // MARK: On its own

    private var onItsOwn: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            MarvinSectionLabel("On its own")
            SupervisorNote("Without a mandate it does only what a plan, a file or the tab itself already settles. Off, it proposes and waits. \(SupervisorStatsLine.advice(model.status?.suggestedBar))")
            ForEach(SupervisorStatus.categories, id: \.self) { switchRow($0) }
        }
        .confirmationDialog(widerSwitch.map { "\(SupervisorSwitch.title($0)) on its own?" } ?? "", isPresented: isSet($widerSwitch)) {
            if let cat = widerSwitch {
                Button("Switch On") { Task { await model.setAutonomy(cat, autonomous: true) } }
            }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text(widerSwitch.map(SupervisorSwitch.what) ?? "")
        }
    }

    private func switchRow(_ cat: String) -> some View {
        let s = model.status
        let on = s?.autonomy[cat] == "autonomous"
        let line = SupervisorStatsLine(stats: s?.stats?[cat], bar: s?.suggestedBar)
        let locked = cat == "confirms" && s?.confirmsEligible != true
        let state = locked ? "Set a tab to “Answer confirms” first" : line.text
        return HStack(alignment: .top, spacing: MarvinSpace.m) {
            VStack(alignment: .leading, spacing: 2) {
                Text(SupervisorSwitch.title(cat)).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                SupervisorNote(state)
                if let w = line.warning {
                    Label(w, systemImage: "exclamationmark.triangle.fill")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 0)
            PaneEnableToggle(isOn: on, name: "\(SupervisorSwitch.title(cat)) on its own", help: SupervisorSwitch.what(cat)) { want in
                if want { widerSwitch = cat } else { Task { await model.setAutonomy(cat, autonomous: false) } }
            }
            .disabled(locked)
            .accessibilityValue("\(on ? "On" : "Off"). \(state)")
        }
        .padding(.vertical, 2)
    }

    // MARK: New tabs

    /// Only where the engine knows the setting.
    @ViewBuilder private var newTabs: some View {
        if let level = model.status?.newTabs?.level {
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                MarvinSectionLabel("New tabs")
                Picker("Level of new tabs", selection: Binding(get: { level }, set: { want in
                    if SupervisorNewTabs.widens(from: level, to: want) { widerLevel = want } else { set(want) }
                })) {
                    ForEach(SupervisorNewTabs.levels, id: \.self) { Text(SupervisorDelegation(rawValue: $0)?.title ?? $0).tag($0) }
                }
                .labelsHidden()
                .controlSize(.small)
                .fixedSize()
                SupervisorNote(SupervisorNewTabs.consequence(level) + " Each tab can be set apart in Work.")
            }
            .confirmationDialog("Change the level of new tabs?", isPresented: isSet($widerLevel)) {
                if let want = widerLevel {
                    Button("Set to \(SupervisorDelegation(rawValue: want)?.title ?? want)") { set(want) }
                }
                Button("Cancel", role: .cancel) {}
            } message: {
                Text((widerLevel.map(SupervisorNewTabs.consequence) ?? "") + " Tabs that are open now keep their level.")
            }
        }
    }

    private func set(_ level: String) { Task { await model.setNewTabs(level) } }

    private func isSet(_ value: Binding<String?>) -> Binding<Bool> {
        Binding(get: { value.wrappedValue != nil }, set: { if !$0 { value.wrappedValue = nil } })
    }
}

enum SupervisorRightsSheet: Identifiable {
    /// `program`: the mandate is for another program, whose name the user types.
    case mandate(SupervisorMandateDraft, changing: SupervisorMandate?, program: Bool = false)
    case grant

    var id: String {
        switch self {
        case .mandate(let d, let m, let p): return "mandate \(d.category) \(m?.id ?? "") \(p)"
        case .grant: return "grant"
        }
    }
}
