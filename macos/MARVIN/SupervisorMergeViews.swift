// SupervisorMergeViews — the standing merge authorisation (ADR-0134, plan [6.6]).
//
// Three surfaces, one rule: the click on the card is the consent.
//  - `SupervisorMergeCardView`: the card a `queue` item of kind `merge` draws —
//    the target and the gate command in FULL, the holds with their time zone,
//    the validity. Approving it is the only thing that creates the authorisation.
//  - `SupervisorMergeStrip`: one line shown at all times above the inspector —
//    on or off, when it expires, Revoke in one click.
//  - `SupervisorMergeSection`: in the Queue segment — the authorisation in
//    full, what the pass is doing, each branch with its prediction, gate exit
//    and commit, each hold and who placed it, and the user's own acts.

import MARVINLogic
import SwiftUI

// MARK: - The card

@MainActor struct SupervisorMergeCardView: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let proposal: SupervisorMergeProposal
    let replaces: SupervisorMergeReplaces?
    let enabled: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(replaces == nil ? "Start a standing merge?" : "Replace the standing merge?")
                .font(MarvinFont.label.weight(.medium))
            ForEach(SupervisorMergePresentation.cardLines(proposal, replaces: replaces), id: \.self) { line in
                Text(line).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
            }
            Text("Target: \(proposal.target)")
                .font(MarvinFont.codeSmall).textSelection(.enabled)
            Text(proposal.gate)
                .font(MarvinFont.codeSmall)
                .textSelection(.enabled)
                .padding(6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).fill(MarvinTheme.background))
                .accessibilityLabel("Gate command: \(proposal.gate)")
            HStack(spacing: 6) {
                if let a = item.actions.first(where: { $0.role == "consent" }) {
                    Button(a.label) { Task { await model.act(item, actionId: a.id) } }.rowChip(.primary)
                }
                if let d = item.actions.first(where: { $0.role == "dismiss" }) {
                    Button(d.label) { Task { await model.act(item, actionId: d.id) } }.rowChip(.neutral)
                }
                if model.inFlight.contains(item.id) { ProgressView().controlSize(.mini) }
                Spacer(minLength: 0)
            }
            if let err = model.itemErrors[item.id] {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "Refused", detail: err),
                                onDismiss: { model.itemErrors[item.id] = nil })
                    .padding(.horizontal, -10)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                .fill(MarvinTheme.elevated)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .stroke(MarvinTheme.border, lineWidth: 1))
        )
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
    }
}

// MARK: - The always-visible line

@MainActor struct SupervisorMergeStrip: View {
    let model: SupervisorModel

    var body: some View {
        HStack(spacing: 8) {
            Text(SupervisorMergePresentation.statusLine(model.merge))
                .font(MarvinFont.detail)
                .foregroundStyle(model.merge?.authorisation?.expired == false ? MarvinTheme.textPrimary : MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 4)
            if model.merge?.authorisation != nil {
                Button("Revoke") { Task { await model.mergeAct { SupervisorMergePresentation.revokeBody(projectId: $0) } } }
                    .rowChip(.neutral)
                    .help("Ends the standing merge now. A gate run in flight is stopped and nothing moves.")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
    }
}

// MARK: - The workspace section

@MainActor struct SupervisorMergeSection: View {
    let model: SupervisorModel
    @State private var sheet = false

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            PaneSectionHeader("Standing merge", count: model.merge?.branches.filter { $0.status == "merged" }.count ?? 0)
                .accessibilityAddTraits(.isHeader)
            if let err = model.mergeError {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "Refused", detail: err),
                                onDismiss: { model.mergeError = nil })
                    .padding(.horizontal, -10)
            }
            if let m = model.merge {
                authorisation(m)
                if let r = m.running {
                    Text(SupervisorMergePresentation.runningLine(r)).font(MarvinFont.detail.weight(.medium)).foregroundStyle(Color.accentColor)
                }
                if let w = SupervisorMergePresentation.waitingForCheckout(m) {
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(w.reason).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning).fixedSize(horizontal: false, vertical: true)
                        Button("Retry") { Task { await model.mergeAct { SupervisorMergePresentation.retryBody(projectId: $0) } } }.rowChip(.neutral)
                    }
                }
                ForEach(m.holds, id: \.branch) { h in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(SupervisorMergePresentation.holdLine(h)).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
                        Button("Release") { Task { await model.mergeAct { SupervisorMergePresentation.releaseHoldBody(projectId: $0, branch: h.branch) } } }.rowChip(.neutral)
                    }
                }
                if !m.branches.isEmpty {
                    Text(SupervisorMergePresentation.summary(m)).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                    ForEach(m.branches) { b in branchRow(b) }
                }
            } else {
                Text("Reading the standing merge…").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
            }
        }
        .task { await model.refreshMerge() }
        .sheet(isPresented: $sheet) {
            SupervisorMergeSheet(replacing: model.merge?.authorisation != nil, onClose: { sheet = false }) { body in
                await model.mergeAct(body, raisesCard: true)
                sheet = false
            }
        }
    }

    private func authorisation(_ m: SupervisorMergeView) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(SupervisorMergePresentation.statusLine(m)).font(MarvinFont.label.weight(.medium)).fixedSize(horizontal: false, vertical: true)
                Spacer(minLength: 4)
                Button(m.authorisation == nil ? "Set Up…" : "Change…") { sheet = true }.rowChip(.neutral)
            }
            if let a = m.authorisation {
                Text(a.gate).font(MarvinFont.codeSmall).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                Text("Time limit \(a.timeoutSeconds / 60) min per gate run.").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                ForEach(a.holds, id: \.pathGlob) { h in
                    Text("Hold: \(SupervisorMergePresentation.ruleLine(h, timeZone: a.timeZone))").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                }
            }
            if model.mergeCardRaised {
                Text("A card in Needs you shows it in full — nothing starts until you approve that card.").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
            }
        }
    }

    private func branchRow(_ b: SupervisorMergeView.Branch) -> some View {
        let s = SupervisorMergePresentation.rowState(b)
        return VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(b.branch).font(MarvinFont.codeSmall).lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 4)
                Text(s.label).font(MarvinFont.detail.weight(.medium)).foregroundStyle(color(s.tone))
            }
            Text(s.reason).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
            let facts = SupervisorMergePresentation.factsLine(b)
            if !facts.isEmpty { Text(facts).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true) }
            if let r = b.report { Text(r).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textMuted).lineLimit(6).textSelection(.enabled) }
        }
        .padding(.vertical, 3)
        .accessibilityElement(children: .combine)
    }

    private func color(_ t: SupervisorMergePresentation.Tone) -> Color {
        switch t {
        case .needsYou: return MarvinTheme.warning
        case .held: return MarvinTheme.warning
        case .active: return .accentColor
        case .done: return MarvinTheme.textMuted
        case .neutral: return MarvinTheme.textPrimary
        }
    }
}

/// Type the target and the gate; Review raises a card that shows them in full. Nothing is authorised from this sheet.
@MainActor struct SupervisorMergeSheet: View {
    let replacing: Bool
    let onClose: () -> Void
    let onReview: (@escaping (String) -> [String: Any]) async -> Void
    @State private var target = ""
    @State private var gate = ""
    @State private var holdsText = ""
    @State private var validDays = SupervisorMergePresentation.defaultValidDays
    @State private var timeoutMinutes = SupervisorMergePresentation.defaultTimeoutMinutes
    @State private var busy = false

    private var parsed: SupervisorMergePresentation.HoldParse { SupervisorMergePresentation.parseHolds(holdsText) }
    private var error: String? {
        parsed.error ?? SupervisorMergePresentation.formError(target: target, gate: gate, validDays: validDays, timeoutMinutes: timeoutMinutes)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: replacing ? "Replace the standing merge" : "Set up a standing merge",
                symbol: "arrow.triangle.merge",
                message: "Finished tab branches merge into one local branch, each only after your gate command exits 0, in a scratch copy — never pushed, tagged or sent as a merge request. This raises a card in Needs you that shows everything in full; it starts when you approve that card, and any change needs a new approval.")
            TextField("Branch to merge into", text: $target).textFieldStyle(.roundedBorder).accessibilityLabel("Target branch")
            TextEditor(text: $gate)
                .font(MarvinFont.code).frame(height: 70)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                .accessibilityLabel("Gate command")
            HStack {
                Stepper("Valid for \(validDays) day\(validDays == 1 ? "" : "s")", value: $validDays, in: 1...SupervisorMergePresentation.maxValidDays)
                Stepper("Gate limit \(timeoutMinutes) min", value: $timeoutMinutes, in: SupervisorMergePresentation.minTimeoutMinutes...SupervisorMergePresentation.maxTimeoutMinutes, step: 15)
            }.font(MarvinFont.label)
            Text("Holds, one per line: a path pattern, a bar, a window in this Mac's local time (\(TimeZone.current.identifier)), e.g. scripts/gate/** | 21:00-07:00")
                .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
            TextEditor(text: $holdsText)
                .font(MarvinFont.code).frame(height: 48)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                .accessibilityLabel("Holds")
            if let e = error, !(target.isEmpty && gate.isEmpty) { Text(e).font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning) }
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                Button("Review on a Card") {
                    busy = true
                    let (t, g, d, m, h) = (target, gate, validDays, timeoutMinutes, parsed.holds)
                    Task { await onReview { SupervisorMergePresentation.proposeBody(projectId: $0, target: t, gate: g, validDays: d, timeoutMinutes: m, holds: h) }; busy = false }
                }
                .buttonStyle(.borderedProminent)
                .disabled(error != nil || busy)
            }
        }
        .marvinSheet(width: 520)
    }
}
