// SupervisorDecidedView — what was decided for the user, newest first
// (ADR-0151): every act under a mandate or an allow-once, with its reason, the
// raw act, and an undo where the engine can offer one. The findings of a check
// (ADR-0059) stand beside the act they are about.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorDecidedView: View {
    let model: SupervisorModel
    @State private var confirmCheck = false
    @State private var shown = 20

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(spacing: MarvinSpace.s) {
                MarvinSectionLabel("Decided for you")
                Spacer(minLength: 0)
                if model.auditing {
                    ProgressView().controlSize(.mini).accessibilityLabel("Checking")
                }
                PaneOverflowMenu(label: "Decided for you, options") {
                    Button("Check These Decisions…") { confirmCheck = true }
                        .disabled(model.auditing || model.decided.value?.isEmpty != false)
                }
            }
            SupervisorAnswerView(answer: model.decided, retry: { Task { await model.load(.decided) } }) { all in
                if let why = model.auditError {
                    PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The check did not finish", detail: why),
                                    onDismiss: { model.auditError = nil })
                        .padding(.horizontal, -10)
                }
                if let audit = model.audit { checked(audit, all) }
                if all.isEmpty {
                    SupervisorNote("Nothing yet. When it decides something for you, under a mandate or because you allowed it once, it is listed here with the reason and a way to undo it.")
                }
                ForEach(SupervisorDecision.days(Array(all.prefix(shown))), id: \.title) { day in
                    Text(day.title)
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .padding(.top, MarvinSpace.xs)
                        .accessibilityAddTraits(.isHeader)
                    ForEach(day.acts) { act in
                        SupervisorDecisionRow(model: model, act: act, tab: tab(act),
                                              findings: model.audit?.findings(about: act) ?? [])
                    }
                }
                if all.count > shown {
                    Button("Show More") { shown += 50 }.rowChip(.neutral)
                }
            }
        }
        .confirmationDialog("Check these decisions?", isPresented: $confirmCheck) {
            Button("Check Now") { Task { await model.checkDecisions() } }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("A separate read-only session goes through the log and looks for acts outside their mandate. It changes nothing. It asks a model, so it costs money.")
        }
    }

    @ViewBuilder private func checked(_ audit: SupervisorAudit, _ all: [SupervisorDecision]) -> some View {
        SupervisorNote(audit.summary())
        ForEach(audit.others(all)) { SupervisorFindingLine(finding: $0) }
    }

    private func tab(_ d: SupervisorDecision) -> String? {
        d.tabTitle ?? d.sessionId.flatMap { SupervisorTabTitle.known(id: $0, inbox: model.inbox) }
    }
}

@MainActor private struct SupervisorDecisionRow: View {
    let model: SupervisorModel
    let act: SupervisorDecision
    let tab: String?
    let findings: [SupervisorAudit.Finding]
    @State private var undoing = false
    @State private var refusal: String?

    private var open: Bool { model.expandedDecisions.contains(act.id) }
    private var headline: String { act.headline(title) }
    private var under: String { act.grantId != nil ? "Allowed once by you" : "Mandate: \(act.label)" }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Button(action: toggle) { head }
                .buttonStyle(.plain)
                .accessibilityLabel(spoken)
                .accessibilityHint(open ? "Hides the reason and the exact act" : "Shows the reason and the exact act")
            ForEach(findings) { SupervisorFindingLine(finding: $0).padding(.leading, 20) }
            if open { detail.padding(.leading, 20) }
        }
        .padding(.vertical, 3)
        .contextMenu {
            if case .possible = act.undo, act.undoneAt == nil { Button("Undo", action: undo) }
            if let id = act.sessionId { Button("Open Tab") { model.showTab(id) } }
        }
    }

    private var head: some View {
        HStack(alignment: .top, spacing: MarvinSpace.m) {
            Image(systemName: open ? "chevron.down" : "chevron.right")
                .font(.system(size: 9, weight: .semibold))
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(width: 12, height: 16)
            VStack(alignment: .leading, spacing: 2) {
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                    Text(headline)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textPrimary)
                        .strikethrough(act.undoneAt != nil)
                        .lineLimit(open ? nil : 2)
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: MarvinSpace.xs)
                    Text(SupervisorDates.clock(act.at))
                        .font(MarvinFont.codeSmall)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize()
                }
                HStack(spacing: MarvinSpace.xs) {
                    if act.isExternal { MarvinBadge(text: "External", tint: MarvinTheme.info) }
                    if let out = act.outcomeLabel {
                        MarvinBadge(text: out, tint: act.undoneAt != nil ? MarvinTheme.textMuted : MarvinTheme.warning)
                    }
                    Text([act.label, tab].compactMap { $0 }.joined(separator: " · "))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
            }
        }
        .contentShape(Rectangle())
    }

    private var detail: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            if act.isExternal { SupervisorNote("Done by \(SupervisorLabels.person(act.by)), with MARVIN's token.") }
            SupervisorNote([under, act.reason].compactMap { $0 }.joined(separator: ". "))
            if let raw = act.act { SupervisorRawAct(act: raw, tab: act.sessionId, heading: headline, title: { act.title($0, title) }) }
            if !act.grounds.isEmpty { SupervisorNote("It went by: \(act.grounds.joined(separator: ", "))") }
            if act.undoneAt == nil {
                switch act.undo {
                case .possible(let what):
                    HStack(spacing: MarvinSpace.m) {
                        Button("Undo", action: undo).rowChip(.neutral).disabled(undoing)
                        SupervisorNote(what.prefix(1).uppercased() + what.dropFirst() + ".")
                    }
                case .impossible(let why):
                    SupervisorNote("No undo. \(why)")
                }
            }
            SupervisorRefusal(why: refusal)
        }
    }

    private var spoken: String {
        [headline, tab.map { "in \($0)" }, "by \(SupervisorLabels.person(act.by))", SupervisorDates.moment(act.at), act.outcomeLabel,
         findings.isEmpty ? nil : "\(findings.count) finding\(findings.count == 1 ? "" : "s")"]
            .compactMap { $0 }.joined(separator: ", ")
    }

    private func title(_ id: String) -> String? { SupervisorTabTitle.known(id: id, inbox: model.inbox) }

    private func toggle() {
        if open { model.expandedDecisions.remove(act.id) } else { model.expandedDecisions.insert(act.id) }
    }

    private func undo() {
        guard !undoing else { return }
        undoing = true
        Task {
            refusal = await model.change(.decided) { SupervisorDecision.undoBody(projectId: $0, id: act.id) }
            undoing = false
            if refusal != nil { model.expandedDecisions.insert(act.id) } else { VoiceOver.announce("Undone: \(headline)") }
        }
    }
}

/// One finding of the check: what looks wrong, and what to do about it.
@MainActor struct SupervisorFindingLine: View {
    let finding: SupervisorAudit.Finding

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
            Image(systemName: "exclamationmark.triangle.fill")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(MarvinTheme.warning)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(finding.title)
                    .font(MarvinFont.detail.weight(.medium))
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                let more = [finding.claim, finding.suggest ?? ""].filter { !$0.isEmpty }.joined(separator: " ")
                if !more.isEmpty { SupervisorNote(more) }
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Finding: \(finding.title). \(finding.claim)")
    }
}
