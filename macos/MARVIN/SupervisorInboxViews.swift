// SupervisorInboxViews — "Needs you is the inbox" (ADR-0127 milestone 6;
// design brief §6.2–§6.5).
//
// The act leads, the advice follows, the grounds are one disclosure away. An
// escalation's headline is the server's deterministic description of the act,
// never the supervisor's prose; the recommendation sits under it, smaller and
// muted. Consent chips carry the server's act verb ("Allow push", "Merge"),
// never "Accept"; an outward or destructive act shows its chip only once the
// card shows the full act; and no chip is a default button or answers Return
// (audit W2, C8). There is no batch path anywhere.

import AppKit
import MARVINLogic
import SwiftUI

// MARK: - Escalation card (§6.2)

/// Where a card is drawn: its sheets open from the surface that holds it (ADR-0128 §3 — one item, two views).
enum SupervisorCardSurface { case pane, chat }

/// A card's sheets, as one value the Supervisor tab presents.
enum SupervisorCardSheet: Identifiable {
    case answer(SupervisorInboxItem), newTabEdit(SupervisorInboxItem), sendEdit(SupervisorInboxItem), raiseCap(SupervisorInboxItem)
    var id: String {
        switch self {
        case .answer(let i): return "answer-\(i.id)"
        case .newTabEdit(let i): return "newtab-\(i.id)"
        case .sendEdit(let i): return "send-\(i.id)"
        case .raiseCap(let i): return "cap-\(i.id)"
        }
    }
}

@MainActor struct SupervisorEscalationCard: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool
    var surface: SupervisorCardSurface = .pane
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var expanded: Bool { model.expandedCards.contains(item.shownKey) }
    private var fullAct: Bool { model.fullActShown.contains(item.shownKey) || expanded }
    private var groundsOpen: Bool { model.groundsShown.contains(item.id) }
    private var busy: Bool { model.inFlight.contains(item.id) }
    private var chips: SupervisorActChips { SupervisorActChips(actions: item.actions, expanded: expanded) }
    private var parts: [SupervisorActPart] { item.rawAct.map { SupervisorCards.parts($0, tab: title) } ?? [] }
    private var inWords: Bool { item.rawAct.map(SupervisorCards.isSaidInWords) ?? false }
    private var said: ActText? {
        item.rawAct.map(SupervisorAct.init).flatMap { $0.isCommand ? nil : ActText($0.words(tab: item.sessionId, title: title)) }
    }
    /// What is cut keeps consent back too, whatever the engine asks for.
    private var isCut: Bool { said?.isCut == true || ActParts(item.unread).isCut || (!inWords && ActParts(parts).isCut) }
    /// A question without its answer has nothing to agree to; it can still be answered.
    private var chosen: [SupervisorInboxItem.Action] {
        chips.chips.filter { !($0.id == "answer" && !SupervisorCards.showsEveryAnswer(item)) && !(untold && $0.role == "consent") }
    }
    private var visible: [SupervisorInboxItem.Action] { chosen.filter { !(isCut && !expanded && $0.role == "consent") } }
    private var untold: Bool { SupervisorCards.hidesAct(item) }
    private var showsReview: Bool { !untold && (chips.showReviewAct || visible.count < chosen.count) }
    private func title(_ id: String) -> String? { SupervisorTabTitle.known(id: id, inbox: model.inbox) }

    /// A right, a plan and what a newer engine asks have a card of their own, wherever this one is mounted.
    @ViewBuilder private var card: some View {
        if item.isBroken {
            SupervisorBrokenCard(model: model, item: item, enabled: enabled)
        } else if SupervisorCards.isRight(item) {
            SupervisorRightCard(model: model, item: item, enabled: enabled)
        } else {
            act
        }
    }

    /// Another act is another card: nothing read or ticked on the old one counts for it.
    var body: some View { card.id(item.shownKey) }

    private var act: some View {
        VStack(alignment: .leading, spacing: 6) {
            whyLine
            rawAct
            ExactUnread(parts: item.unread, isOpen: opened)
            if let note = SupervisorChat.sendNote(item) {
                Text(note)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            recommendation
            if !item.grounds.isEmpty { SupervisorGroundsDisclosure(model: model, item: item) }
            chipRow
            if let err = model.itemErrors[item.id] {
                PaneNoticeStrip(notice: err,
                                onDismiss: { model.itemErrors[item.id] = nil })
                    .padding(.horizontal, -10)
            }
        }
        .supervisorCard()
        .opacity(enabled ? 1 : 0.55)
        .disabled(!enabled || busy)
        .transition(reduceMotion ? .identity : .opacity)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(accessibilityLabel)
        .accessibilityValue(accessibilityValue)
        .accessibilityActions {
            ForEach(visible) { a in
                Button(a.label) { perform(a) }
            }
            if showsReview { Button("Show Exact Act") { reviewAct() } }
            if !item.grounds.isEmpty { Button("Show Grounds") { model.groundsShown.insert(item.id) } }
            if let sid = item.sessionId { Button("Open Tab") { model.showTab(sid) } }
            if item.question != nil { Button("Answer Differently") { present(.answer(item)) } }
        }
    }

    // 1. Why it is here — the server's reason label.
    private var whyLine: some View {
        HStack(spacing: 4) {
            Image(systemName: SupervisorInboxItem.glyph(forKind: item.kind))
                .font(.system(size: 9.5, weight: .semibold))
                .foregroundStyle(item.escalatedBecause.code == "human-only" ? MarvinTheme.textPrimary : MarvinTheme.warning)
                .accessibilityHidden(true)
            Text(SupervisorCards.plain(item.escalatedBecause.label, tab: title))
                .font(MarvinFont.detail.weight(.medium))
                .foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            if !enabled {
                Text("Reconnecting…")
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize()
            }
        }
    }

    // 2. The raw act — it leads the card.
    @ViewBuilder
    private var rawAct: some View {
        if !answers.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.m) {
                ForEach(Array(answers.enumerated()), id: \.offset) { _, a in question(a) }
            }
        } else if let act = item.rawAct {
            VStack(alignment: .leading, spacing: 3) {
                if act.outward || act.destructive {
                    // The glyph carries the hue; the words stay legible (orange text is ~2:1 on light chrome).
                    Label {
                        Text(act.destructive ? "Destroys work" : "Leaves this Mac").foregroundStyle(MarvinTheme.textPrimary)
                    } icon: {
                        Image(systemName: act.destructive ? "trash" : "arrow.up.forward.app").foregroundStyle(MarvinTheme.warning)
                    }
                    .font(MarvinFont.detail)
                    .fixedSize()
                }
                if let said { ExactText(text: said, isCode: false, isWhole: fullAct) }
                if let p = item.preview { previewLine(p) }
                if fullAct || !inWords {
                    ExactAct(parts: parts, isOpen: opened)
                } else {
                    Button("Show Exact Act") { reviewAct() }
                        .buttonStyle(.link)
                        .font(MarvinFont.detail)
                }
                if untold {
                    SupervisorNote("The rest of it was not sent, so you cannot say yes here.\(item.sessionId == nil ? "" : " Answer it in the tab.")")
                } else if showsReview, !isCut, let more = SupervisorCards.leftOut(act) {
                    SupervisorNote(more)
                }
            }
        } else if let pc = item.postureChange {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(pc.widenedDimensions, id: \.self) { dim in
                    Label("\(SupervisorCards.setting(dim)): \(SupervisorCards.value(dim, pc.from?[dim])) → \(SupervisorCards.value(dim, pc.to?[dim]))",
                          systemImage: "arrow.up.right")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textPrimary)
                }
            }
        }
    }

    private var answers: [SupervisorCards.Answer] { SupervisorCards.answers(item) }

    /// The question, and in a frame what the click answers to it.
    private func question(_ a: SupervisorCards.Answer) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Text(ActText.visible(a.question))
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
            if !a.chosen.isEmpty || a.other != nil {
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    ForEach(Array(a.chosen.enumerated()), id: \.offset) { _, o in
                        VStack(alignment: .leading, spacing: 1) {
                            Text(ActText.visible(o.label)).font(MarvinFont.detail.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                                .fixedSize(horizontal: false, vertical: true)
                            if let d = o.description, !d.isEmpty { SupervisorNote(d) }
                        }
                        .accessibilityElement(children: .combine)
                        .accessibilityLabel("Recommended: \(o.label). \(o.description ?? "")")
                    }
                    if let other = a.other {
                        VStack(alignment: .leading, spacing: 1) {
                            SupervisorNote(a.chosen.isEmpty ? "In its own words" : "And in its own words")
                            ExactText(text: ActText(other), isCode: false)
                        }
                        .accessibilityElement(children: .combine)
                    }
                }
                .padding(6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
            }
            if a.chosen.isEmpty, a.other == nil {
                SupervisorNote("\(a.others) option\(a.others == 1 ? "" : "s"); none is recommended.")
            } else if a.others > 0 {
                SupervisorNote("\(a.others) other option\(a.others == 1 ? "" : "s")")
            }
        }
    }

    private func previewLine(_ p: SupervisorInboxItem.Preview) -> some View {
        let text: String
        switch p.verdict {
        case "clean": text = "clean · +\(p.added) −\(p.removed)"
        case "behind": text = "behind by \(p.behind ?? 0) · +\(p.added) −\(p.removed)"
        case "conflict": text = "conflicts in " + p.conflictFiles.joined(separator: ", ")
        default: text = "preview unavailable"
        }
        return VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            Label(ActText.visible(text), systemImage: p.verdict == "conflict" ? "exclamationmark.triangle.fill" : "arrow.triangle.merge")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(p.verdict == "conflict" ? MarvinTheme.warning : MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
            if let note = p.mergeNote { SupervisorNote(ActText.visible(note)) }
        }
    }

    // 3. The recommendation — subordinate to the act.
    @ViewBuilder
    private var recommendation: some View {
        if let r = item.recommendation {
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 4) {
                    Image(systemName: SupervisorMark.symbol)
                        .font(.system(size: 9.5))
                        .foregroundStyle(MarvinTheme.textMuted)
                        .accessibilityHidden(true)
                    (Text("Supervisor recommends ") + Text(verb(r.actionId)).fontWeight(.semibold))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                }
                let advice = SupervisorCards.advice(item)
                if !advice.isEmpty {
                    Text(ActText.visible(advice))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                        .padding(.leading, 14)
                }
            }
        }
    }

    // 4. Act chips, on their own line, at every width. They wrap rather than widen the
    // card: in the Supervisor tab's 170 pt column at 260, one row pushed it off the edge.
    private var chipRow: some View {
        WrapLayout(spacing: 6, lineSpacing: 4) {
            ForEach(visible) { a in
                ConsentButton(a.label, for: item.shownKey) { perform(a) }
                    .rowChip(a.id == chips.primaryId ? .primary : .neutral)
                    .help(help(a))
            }
            if showsReview {
                Button("Review Act…") { reviewAct() }
                    .rowChip(.neutral)
                    .help("Shows the whole act first. Its consent chip appears once you have seen it.")
            }
            if busy { ProgressView().controlSize(.mini) }
            moreMenu
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var moreMenu: some View {
        Menu {
            if let sid = item.sessionId {
                Button("Open Tab") { model.showTab(sid) }
            }
            if item.question != nil {
                Button("Answer Differently…") { present(.answer(item)) }
            }
            if let act = item.rawAct {
                Button("Copy Act") {
                    NSPasteboard.general.clearContents()
                    NSPasteboard.general.setString(SupervisorAct(act).full, forType: .string)
                }
            }
            ForEach(chips.menu) { a in
                Button(a.label) { perform(a) }
            }
        } label: {
            Image(systemName: "ellipsis")
                .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("More")
        .accessibilityLabel("More for this escalation")
    }

    private var opened: Binding<Bool> {
        Binding(get: { fullAct }, set: {
            if $0 { reviewAct() } else { model.fullActShown.remove(item.shownKey); model.expandedCards.remove(item.shownKey) }
        })
    }

    private func reviewAct() {
        model.expandedCards.insert(item.shownKey)
        model.fullActShown.insert(item.shownKey)
    }

    private func perform(_ a: SupervisorInboxItem.Action) {
        switch a.id {
        case "answer-edit": present(.answer(item))
        case "edit": present(SupervisorChat.sendText(item) != nil ? .sendEdit(item) : .newTabEdit(item))
        case "raise-cap": present(.raiseCap(item))
        default: Task { await model.act(item, actionId: a.id) }
        }
    }

    private func present(_ sheet: SupervisorCardSheet) {
        if surface == .chat { model.chatSheet = sheet; return }
        switch sheet {
        case .answer(let i): model.answerSheetItem = i
        case .newTabEdit(let i): model.newTabEditItem = i
        case .sendEdit(let i): model.sendEditItem = i
        case .raiseCap(let i): model.raiseCapItem = i
        }
    }

    private func verb(_ actionId: String) -> String {
        item.actions.first { $0.id == actionId }?.label ?? actionId.capitalized
    }

    private func help(_ a: SupervisorInboxItem.Action) -> String {
        switch a.role {
        case "consent": return "\(a.label) — performed as you, on this act."
        case "refuse": return "\(a.label) — the tab is told no and carries on."
        case "edit": return "Change it before it runs."
        default: return a.label
        }
    }

    private var accessibilityLabel: String {
        let tab = item.tabTitle.map { "\($0) tab" } ?? "supervisor"
        let act = item.question?.questions.first?.question ?? item.rawAct.map { SupervisorAct($0).words(tab: item.sessionId, title: title) } ?? item.newTab?.firstMessage ?? ""
        return "Escalation, \(tab): \(item.escalatedBecause.label). \(act)"
    }

    private var accessibilityValue: String {
        var parts: [String] = []
        if let r = item.recommendation { parts.append("Supervisor recommends: \(verb(r.actionId)).") }
        if !item.grounds.isEmpty {
            parts.append("\(item.grounds.count) ground\(item.grounds.count == 1 ? "" : "s"), \(item.strongGroundCount) strong.")
        }
        return parts.joined(separator: " ")
    }
}

// MARK: - Supervisor rows in Needs you (§6.3)

@MainActor struct SupervisorInboxRow: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool
    var focused = false
    /// A narrow pane: the card starts at the row's edge, not under its title.
    var compact = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Image(systemName: SupervisorMark.symbol)
                    .font(.system(size: 9.5, weight: .medium))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .frame(width: 10)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text("Supervisor").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1)
                    Text(subtitle)
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.tail)
                }
                Spacer(minLength: 0)
            }
            SupervisorItemCard(model: model, item: item, enabled: enabled)
                .padding(.leading, compact ? 0 : 16)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 3)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip, style: .continuous)
                .stroke(focused ? Color.accentColor.opacity(0.6) : Color.clear, lineWidth: 1)
        )
    }

    private var subtitle: String {
        switch item.kind {
        case "new-tab": return SupervisorDates.moment(item.createdAt)
        // A broken card and the plain one have a title of their own.
        case "guardrail" where !item.isBroken, "queue" where !item.isBroken && !SupervisorCards.isRight(item): return item.escalatedBecause.label
        default: return SupervisorDates.moment(item.createdAt)
        }
    }
}

/// One inbox item, drawn by its kind: the same element, with the same actions, in
/// *Needs you* and under a reply in the Supervisor tab (ADR-0128 §3 — one item, two views).
@MainActor struct SupervisorItemCard: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool
    var surface: SupervisorCardSurface = .pane

    /// Another act is another card: nothing read or ticked on the old one counts for it.
    var body: some View { card.id(item.shownKey) }

    @ViewBuilder private var card: some View {
        if item.isBroken {
            SupervisorBrokenCard(model: model, item: item, enabled: enabled)
        } else if item.kind == "new-tab", let nt = item.newTab {
            SupervisorNewTabCard(model: model, item: item, newTab: nt, enabled: enabled, surface: surface)
        } else if item.kind == "guardrail" {
            SupervisorGuardrailStrip(model: model, item: item, enabled: enabled, surface: surface)
        } else if item.kind == "queue", let card = item.queue, card.kind == "merge", card.proposal != nil {
            SupervisorMergeCardView(model: model, item: item, card: card, enabled: enabled)
        } else if item.kind == "queue", let card = item.queue, ["entries", "guard", "hold"].contains(card.kind) {
            // An unknown card kind from a newer sidecar falls through to the plain escalation below.
            SupervisorQueueCardView(model: model, item: item, card: card, enabled: enabled)
        } else {
            SupervisorEscalationCard(model: model, item: item, enabled: enabled, surface: surface)
        }
    }
}

/// A guardrail (budget, breaker, refusals, nudge cap): its notice, and its verb on its own line.
@MainActor struct SupervisorGuardrailStrip: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool
    var surface: SupervisorCardSurface = .pane

    /// The detail is a sentence, so it reads in the UI face rather than the
    /// strip's monospaced one. In the pane the row already names the cause.
    private var sentences: String {
        let label = item.escalatedBecause.label
        guard let detail = item.guardrail?.detail, !detail.isEmpty else { return label }
        if surface == .pane { return detail }
        return (label.hasSuffix(".") ? label : label + ".") + " " + detail
    }

    var body: some View {
        let verb = item.guardrail?.verb
        let title: String
        switch verb {
        case "raise-cap": title = "Raise Cap…"
        case "resume": title = "Resume"
        case "open-tab": title = "Open Tab"
        default: title = item.actions.first?.label ?? "Open Log"
        }
        // The verb sits on its own line (§5): beside the notice it took the
        // width the text needed and wrapped the detail one word per line at 260.
        return VStack(alignment: .leading, spacing: 4) {
            PaneNoticeStrip(
                notice: PaneNotice(kind: item.escalatedBecause.code == "budget" ? .warning : .error,
                                   headline: sentences),
                onDismiss: {
                    if let d = item.actions.first(where: { $0.role == "dismiss" }) { Task { await model.act(item, actionId: d.id) } }
                }
            )
            .padding(.horizontal, -10)
            ConsentButton(title, for: item.shownKey) {
                if verb == "raise-cap" {
                    if surface == .chat { model.chatSheet = .raiseCap(item) } else { model.raiseCapItem = item }
                    return
                }
                if let a = item.actions.first(where: { $0.role == "consent" }) ?? item.actions.first {
                    Task { await model.act(item, actionId: a.id) }
                } else {
                    model.openWorkspace(page: .log)
                }
            }
            .rowChip(.primary)
            SupervisorItemRefusal(model: model, item: item)
        }
        .disabled(!enabled)
    }
}

/// Something the user should know before a yes that nobody could find out.
@MainActor struct SupervisorUnknownNote: View {
    let text: String
    init(_ text: String) { self.text = text }

    var body: some View {
        Label {
            Text(ActText.visible(text)).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
        } icon: {
            Image(systemName: "questionmark.circle").foregroundStyle(MarvinTheme.warning).accessibilityHidden(true)
        }
        .font(MarvinFont.detail)
    }
}

/// The new-tab proposal (ADR-0127 §4 item 7), also of an investigation and of the
/// backlog: the first message, the tree and the settings are the act, so they lead.
@MainActor struct SupervisorNewTabCard: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let newTab: SupervisorInboxItem.NewTab
    let enabled: Bool
    var surface: SupervisorCardSurface = .pane

    private var isOpen: Bool { model.expandedCards.contains(item.shownKey) }
    private var message: [SupervisorActPart] { [SupervisorActPart("Its first message", newTab.firstMessage)] }
    private var isCut: Bool { ActParts(message).isCut || ActParts(item.unread).isCut }
    private var opened: Binding<Bool> {
        Binding(get: { isOpen }, set: { if $0 { model.expandedCards.insert(item.shownKey) } else { model.expandedCards.remove(item.shownKey) } })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            SupervisorCardHead(symbol: SupervisorInboxItem.glyph(forKind: item.kind), title: SupervisorCards.title(item),
                               line: SupervisorCards.askedForTab(newTab) ?? item.escalatedBecause.label + ".", enabled: enabled)
            if let title = newTab.title {
                Text(ActText.visible(title)).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let why = item.recommendation?.text, !why.isEmpty { SupervisorNote(SupervisorCards.plain(why.replacingOccurrences(of: "`", with: ""))) }
            ExactAct(parts: message, isOpen: opened, label: "Its first message")
            SupervisorFactList(facts: SupervisorCards.facts(newTab))
            if let unknown = SupervisorCards.notCompared(newTab) { SupervisorUnknownNote(unknown) }
            ExactUnread(parts: item.unread, isOpen: opened)
            if !item.grounds.isEmpty { SupervisorGroundsDisclosure(model: model, item: item) }
            SupervisorConsentChips(model: model, item: item, locked: isCut && !isOpen,
                                   review: { model.expandedCards.insert(item.shownKey) },
                                   edit: { if surface == .chat { model.chatSheet = .newTabEdit(item) } else { model.newTabEditItem = item } }) {}
        }
        .supervisorCard()
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(SupervisorCards.title(item)) First message: \(newTab.firstMessage)")
    }
}

// MARK: - Shadow "would answer" (§6.4)

@MainActor struct SupervisorProposalLine: View {
    let model: SupervisorModel
    let proposal: SupervisorProposalWire
    let revealedOnServer: Bool

    private var revealed: Bool { revealedOnServer || model.revealed.contains(proposal.ledgerId) }

    var body: some View {
        let said = SupervisorCards.proposal(proposal)
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 4) {
                Image(systemName: SupervisorMark.symbol)
                    .font(.system(size: 9.5))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .accessibilityHidden(true)
                if revealed {
                    SupervisorNote(said.line)
                } else {
                    Text("Supervisor proposed an answer").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                    Text("·").foregroundStyle(MarvinTheme.textMuted)
                    Button("Reveal") { Task { await model.reveal(ledgerId: proposal.ledgerId) } }
                        .buttonStyle(.link)
                        .font(MarvinFont.detail)
                        .help("Blind until you look: revealing is recorded, so agreement can be read with and without it.")
                }
                Spacer(minLength: 0)
            }
            if revealed {
                ForEach(Array(said.own.enumerated()), id: \.offset) { _, part in
                    VStack(alignment: .leading, spacing: 1) {
                        SupervisorNote(part.title)
                        ExactText(text: ActText(part.text), isCode: false, isWhole: true)
                    }
                    .accessibilityElement(children: .combine)
                    .padding(.leading, 14)
                }
            }
            if revealed, !proposal.grounds.isEmpty {
                SupervisorGroundsList(grounds: proposal.grounds).padding(.leading, 14)
            }
        }
        .padding(.leading, 16)
        .accessibilityElement(children: .contain)
    }
}

// MARK: - Delegation chip (§6.5)

@MainActor struct SupervisorDelegationChip: View {
    let model: SupervisorModel
    let sessionId: String
    let tabTitle: String
    let level: SupervisorDelegation
    let sharedCheckout: Bool
    let lastActAt: String?
    /// The workspace's Tabs list names the level beside its glyph (§13.6);
    /// the pane row keeps the glyph alone (§6.5).
    var showsLabel: Bool = false

    var body: some View {
        Menu {
            ForEach(SupervisorDelegation.allCases, id: \.self) { l in
                Button {
                    Task { await model.delegate(sessionId, l) }
                } label: {
                    if l == level { Label(l.title, systemImage: "checkmark") } else { Text(l.title) }
                    Text(l.consequence + (sharedCheckout && l != .off ? ". Sends wait while another session works in this checkout" : ""))
                }
            }
        } label: {
            if showsLabel {
                // A native pull-down: the level is a setting, and a setting
                // reads as a control (§13.6).
                Label(level.title, systemImage: level.glyph)
            } else {
                // R2-11 — a glyph alone read as an unchecked radio button on every
                // row. It keeps its place in the row, gets a 24 x 20 target, and
                // says what it is on hover and to VoiceOver.
                Image(systemName: level.glyph)
                    .font(.system(size: 11, weight: level == .answerConfirms ? .semibold : .regular))
                    .foregroundStyle(level == .answerConfirms ? MarvinTheme.textPrimary : MarvinTheme.textMuted)
                    .frame(width: 24, height: MarvinIcon.hitMinimum)
                    .contentShape(Rectangle())
            }
        }
        .modifier(DelegationMenuStyle(labelled: showsLabel))
        .help("Supervisor delegation for \(tabTitle): \(level.title). \(level.consequence). Click to change."
              + (lastActAt.map { " Last act \($0.prefix(16).replacingOccurrences(of: "T", with: " "))." } ?? ""))
        .accessibilityLabel("Supervisor delegation for \(tabTitle)")
        .accessibilityValue(level.spoken)
        .accessibilityHint("Opens a menu to change how far the supervisor may act on this tab")
    }
}

// MARK: - Sheets the inbox opens

/// "Edit…" on a new-tab proposal (ADR-0128 §5): the first message and the
/// title change freely; the posture can only narrow and the delegation only
/// lower — each picker offers only what the server accepts (`SupervisorNewTabEdit`).
/// The `edit` action opens the tab, so its button names that act, and nothing
/// here is a default button: Return is a newline in the brief, Esc cancels.
@MainActor struct SupervisorNewTabEditSheet: View {
    typealias Edit = SupervisorNewTabEdit
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let onClose: () -> Void
    private let proposed: Edit.Fields
    @State private var chosen: Edit.Fields
    @State private var catalog: [Edit.CatalogModel]
    private let loadsCatalog: Bool
    @State private var size: CGSize
    @State private var sending = false
    @State private var unreadIsOpen = false
    // Remembered like the chat composer's height (`marvin.chat.editorHeight`).
    @AppStorage("marvin.supervisor.newTabEdit.width") private var savedWidth: Double = 0
    @AppStorage("marvin.supervisor.newTabEdit.height") private var savedHeight: Double = 0

    /// `catalog` / `window`: fixed inputs for the snapshot harness; nil reads `/api/models` and the key window.
    init(model: SupervisorModel, item: SupervisorInboxItem, onClose: @escaping () -> Void,
         catalog: [SupervisorNewTabEdit.CatalogModel]? = nil, window: CGSize? = nil) {
        self.model = model
        self.item = item
        self.onClose = onClose
        let fields = Edit.Fields(item)
        proposed = fields
        _chosen = State(initialValue: fields)
        _catalog = State(initialValue: catalog ?? [])
        loadsCatalog = catalog == nil
        let w = UserDefaults.standard.double(forKey: "marvin.supervisor.newTabEdit.width")
        let h = UserDefaults.standard.double(forKey: "marvin.supervisor.newTabEdit.height")
        _size = State(initialValue: Edit.sheetSize(
            window: window ?? (NSApp.keyWindow ?? NSApp.mainWindow)?.frame.size,
            remembered: window == nil && w > 0 && h > 0 ? CGSize(width: w, height: h) : nil))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Edit the new tab",
                symbol: SupervisorMark.symbol,
                message: "Change the first message and the title. The posture and the delegation can only narrow from what the card proposed. Opening the tab stays your click.")
            briefHeader
            ChatTextEditor(text: $chosen.firstMessage, onSubmit: {}, returnSubmits: false)
                .frame(minHeight: 120, maxHeight: .infinity)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                .accessibilityLabel("First message")
                .accessibilityHint("Return inserts a new line")
                .layoutPriority(1)
            if let note = ActText(chosen.firstMessage).fieldNote { ExactNote(note) }
            fields
            if !wider.isEmpty {
                SupervisorNote("Wider than your latest tab, as proposed:")
                SupervisorFactList(facts: wider)
            }
            if let unknown = item.newTab.flatMap(SupervisorCards.notCompared) { SupervisorUnknownNote(unknown) }
            ExactUnread(parts: item.unread, isOpen: $unreadIsOpen)
            MarvinSheetFooter {
                Button("Cancel", action: onClose)
                    .keyboardShortcut(.cancelAction)
                    .accessibilityLabel("Cancel, keep the card as proposed")
                // No default action: Return never consents (ADR-0128).
                ConsentButton("Open With These Changes", for: item.shownKey) {
                    sending = true
                    Task {
                        await model.act(item, actionId: "edit", edits: Edit.edits(proposed: proposed, chosen: chosen))
                        onClose()
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(sending || SupervisorChat.sendable(chosen.firstMessage) == nil || (!unreadIsOpen && ActParts(item.unread).isCut))
                .accessibilityLabel("Open the tab with these changes")
            }
        }
        .padding(MarvinSpace.sheet)
        .frame(minWidth: Edit.minSize.width, idealWidth: size.width, maxWidth: .infinity,
               minHeight: Edit.minSize.height, idealHeight: size.height, maxHeight: .infinity)
        .onGeometryChange(for: CGSize.self) { $0.size } action: { s in
            savedWidth = Double(s.width.rounded())
            savedHeight = Double(s.height.rounded())
        }
        .task { if loadsCatalog { await loadCatalog() } }
    }

    private var wider: [SupervisorFact] { item.newTab.map { SupervisorCards.facts($0).filter(\.widens) } ?? [] }

    private var briefHeader: some View {
        let edited = chosen.firstMessage != proposed.firstMessage
        return HStack(spacing: 8) {
            Text("First message").font(MarvinFont.label.weight(.semibold))
            Text(edited ? "edited" : "as proposed")
                .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
            Spacer()
            if chosen.firstMessage.trimmingCharacters(in: .whitespacesAndNewlines).count > SupervisorChat.maxMessageChars {
                Text("Over \(SupervisorChat.maxMessageChars) characters — shorten it to open the tab")
                    .font(MarvinFont.detail).foregroundStyle(MarvinTheme.warning)
            }
            if edited {
                Button("Restore Proposed") { chosen.firstMessage = proposed.firstMessage }
                    .buttonStyle(.link).font(MarvinFont.detail)
                    .accessibilityLabel("Restore the proposed first message")
            }
        }
    }

    private var fields: some View {
        Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 10, verticalSpacing: 8) {
            row("Title", proposed: proposed.title.isEmpty ? "none, named from the first commit" : proposed.title) {
                TextField("Title", text: $chosen.title, prompt: Text("Named from the first commit"))
                    .textFieldStyle(.roundedBorder)
                    .accessibilityLabel("Tab title")
            }
            pickerRow("Delegation", spoken: "Supervisor delegation", field: \.delegation,
                      choices: Edit.delegations(proposed: proposed.delegation),
                      display: { SupervisorDelegation(rawValue: $0)?.title ?? $0 })
            pickerRow("Strategy", spoken: "Permission strategy", field: \.strategy,
                      choices: Edit.strategies(proposed: proposed.strategy), display: { $0 })
            pickerRow("Mode", spoken: "Mode", field: \.mode,
                      choices: Edit.modes(proposed: proposed.mode), display: { $0.capitalized })
            pickerRow("Model", spoken: "Model", field: \.model,
                      choices: Edit.models(proposed: proposed.model, catalog: catalog).map(\.id),
                      display: modelName)
            pickerRow("Effort", spoken: "Reasoning effort", field: \.effort,
                      choices: Edit.efforts(proposed: proposed.effort, available: ModelList.shared.efforts(of: chosen.model) + [chosen.effort]),
                      display: SupervisorEffortPicker.title(forKey:))
        }
    }

    private func modelName(_ id: String) -> String {
        if id == proposed.model, let l = item.newTab?.posture?.modelLabel, !l.isEmpty { return l }
        return catalog.first { $0.id == id }?.displayName ?? (id.isEmpty ? "default" : id)
    }

    private func row<C: View>(_ label: String, proposed: String, @ViewBuilder _ control: () -> C) -> some View {
        GridRow {
            Text(label).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                .gridColumnAlignment(.trailing)
                .accessibilityHidden(true)
            control().frame(minWidth: 150, maxWidth: 300, alignment: .leading)
            Text("proposed: \(proposed)")
                .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                .lineLimit(1).truncationMode(.tail)
                .accessibilityHidden(true)
        }
    }

    /// One choice → shown, not pickable: nothing narrower is something the server would accept.
    private func pickerRow(_ label: String, spoken: String, field: WritableKeyPath<Edit.Fields, String>,
                           choices: [String], display: @escaping (String) -> String) -> some View {
        let was = proposed[keyPath: field].isEmpty ? "not stated" : display(proposed[keyPath: field])
        let selection = $chosen[dynamicMember: field]
        return row(label, proposed: was) {
            if choices.isEmpty {
                Text("as proposed (not stated)")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                    .accessibilityLabel("\(spoken): as proposed, not stated; nothing narrower can be chosen")
            } else {
                Picker(label, selection: selection) {
                    ForEach(choices, id: \.self) { Text(display($0)).tag($0) }
                }
                .labelsHidden()
                .disabled(choices.count < 2)
                .help(choices.count < 2 ? "Nothing narrower than the proposal can be chosen here" : "Only the proposal and narrower choices are offered")
                .accessibilityLabel(spoken)
                .accessibilityValue(display(selection.wrappedValue))
                .accessibilityHint(choices.count < 2
                    ? "Fixed at the proposed \(was); nothing narrower can be chosen"
                    : "Proposed \(was); only the proposal and narrower choices are offered")
            }
        }
    }

    private func loadCatalog() async {
        struct Wire: Decodable {
            struct Pricing: Decodable { let prompt: String? }
            struct Model: Decodable { let id: String; let displayName: String; let tier: String; let pricing: Pricing? }
            let models: [Model]
        }
        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/models"))
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        // A failed fetch leaves only the proposed model on offer — never a wider one.
        guard let (data, _) = try? await UserKey.send(req) else { return }
        ModelList.shared.read(data)
        guard let wire = try? JSONDecoder().decode(Wire.self, from: data) else { return }
        catalog = wire.models.map {
            Edit.CatalogModel(id: $0.id, displayName: $0.displayName, tier: $0.tier,
                              promptPrice: $0.pricing?.prompt.flatMap(Double.init))
        }
    }
}

/// [7.2] — a send card's "Edit…": the text only, never the tab or the kind (ADR-0128 §4).
/// The words stay the supervisor's, marked edited; the server checks them again when sent.
@MainActor struct SupervisorSendEditSheet: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let onClose: () -> Void
    @State private var text = ""
    @State private var unreadIsOpen = false

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Edit the message",
                symbol: SupervisorMark.symbol,
                message: "It goes to \(item.tabTitle ?? "the tab") as the supervisor's message, marked as edited by you. Sending stays your click.")
            TextEditor(text: $text)
                .font(MarvinFont.label)
                .hidesIdleScroller()
                .frame(height: 140)
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                .accessibilityLabel("Message to the tab")
            if let note = ActText(text).fieldNote { ExactNote(note) }
            ExactUnread(parts: item.unread, isOpen: $unreadIsOpen)
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                // No default action: Return never consents (brief §9.1).
                ConsentButton("Send to the Tab", for: item.shownKey) {
                    Task {
                        await model.act(item, actionId: "edit", edits: ["text": text])
                        onClose()
                    }
                }
                .buttonStyle(.borderedProminent)
                .disabled(SupervisorChat.sendable(text) == nil || (!unreadIsOpen && ActParts(item.unread).isCut))
            }
        }
        .marvinSheet(width: 460)
        .onAppear { text = SupervisorChat.sendText(item) ?? "" }
    }
}

/// "Raise cap…" — the user's own act, applied at once and ledgered.
@MainActor struct SupervisorRaiseCapSheet: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem?
    let onClose: () -> Void
    @State private var cap: Double = 20

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Raise the daily cap",
                symbol: "dollarsign.circle",
                message: "Today's spend is \(String(format: "$%.2f", model.status?.budget.spentUsd ?? 0)). The supervisor resumes once the cap is above it.")
            HStack(spacing: MarvinSpace.m) {
                TextField("Daily cap", value: $cap, format: .currency(code: "USD"))
                    .textFieldStyle(.roundedBorder)
                    .frame(width: 100)
                    .accessibilityLabel("New daily cap in dollars")
                Stepper("Daily cap", value: $cap, in: 1...1000, step: 5).labelsHidden()
            }
            MarvinSheetFooter {
                Button("Cancel", action: onClose).keyboardShortcut(.cancelAction)
                // No default action: raising the cap spends money.
                ConsentButton("Raise Cap", for: item?.shownKey) {
                    Task {
                        if let item, item.actions.contains(where: { $0.id == "raise-cap" }) {
                            await model.act(item, actionId: "raise-cap", edits: ["capUsd": cap])
                        } else {
                            await model.setCap(cap)
                        }
                        onClose()
                    }
                }
                .buttonStyle(.borderedProminent)
            }
        }
        .marvinSheet(width: 380)
        .onAppear { cap = max(20, ((model.status?.budget.capUsd ?? 10) * 2).rounded()) }
    }
}

extension SupervisorInboxItem {
    /// The inbox question as the confirm the existing AskQuestionSheet reads,
    /// so "Answer…" uses the one question form the app has (§6.2).
    var asQuestionConfirm: ConfirmRequest? {
        guard let qs = question?.questions, !qs.isEmpty else { return nil }
        let questionsJSON: [[String: Any]] = qs.map { q in
            var d: [String: Any] = ["question": q.question, "header": q.header ?? "Choose", "multiSelect": q.multiSelect ?? false]
            d["options"] = q.options.map { o in ["label": o.label, "description": o.description ?? ""].merging(o.preview.map { ["preview": $0] } ?? [:]) { a, _ in a } }
            return d
        }
        guard let data = try? JSONSerialization.data(withJSONObject: ["questions": questionsJSON]),
              let input = try? JSONDecoder().decode(ChatJSON.self, from: data) else { return nil }
        return ConfirmRequest(turnId: linkedConfirm?.turnId ?? "", toolUseId: linkedConfirm?.toolUseId ?? id,
                              toolName: "AskUserQuestion", input: input, reason: nil, title: nil,
                              description: nil, displayName: nil)
    }
}

/// The pane row's glyph-only menu, or the workspace's native labelled pull-down.
private struct DelegationMenuStyle: ViewModifier {
    let labelled: Bool
    func body(content: Content) -> some View {
        if labelled {
            content.menuStyle(.button).controlSize(.small).fixedSize()
        } else {
            content.menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().padding(3)
        }
    }
}
