// SupervisorRightCards — the cards on which the user gives a right, and those
// that say one no longer counts (ADR-0151, ADR-0152; design in
// docs/design/supervisor-screens.md, "Cards").
//
// One frame, one order: what is asked, who asks, exactly what the click gives,
// then the engine's own buttons. A long act keeps consent back until all of it
// was opened. What a card says is decided in `SupervisorCards`; the same view
// stands in Needs you (260 pt) and under a reply. No chip answers Return.

import AppKit
import MARVINLogic
import SwiftUI

// MARK: - The frame

extension View {
    /// The surface of a card in the inbox.
    func supervisorCard() -> some View {
        padding(MarvinSpace.m)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                    .fill(MarvinTheme.elevated)
                    .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                        .stroke(MarvinTheme.border, lineWidth: 1))
            )
    }
}

/// What is asked, and who asks.
@MainActor struct SupervisorCardHead: View {
    let symbol: String
    let title: String
    var line: String? = nil
    var enabled = true

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(MarvinTheme.warning)
                .frame(width: 14)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(ActText.visible(title))
                    .font(MarvinFont.label.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
                    .accessibilityAddTraits(.isHeader)
                if let line { SupervisorNote(line) }
                if !enabled { SupervisorNote("Reconnecting…") }
            }
            Spacer(minLength: 0)
        }
    }
}

// MARK: - What the click gives

/// Terms as name and value. A changed one says what stands now and what would.
@MainActor struct SupervisorFactList: View {
    let facts: [SupervisorFact]

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            ForEach(facts) { f in
                // Paths need the whole width; everything else reads as a list.
                if f.isCode {
                    VStack(alignment: .leading, spacing: 2) { name(f); value(f) }.accessibilityElement(children: .combine)
                } else {
                    HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                        name(f).frame(width: 84, alignment: .leading)
                        value(f)
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
    }

    private func name(_ f: SupervisorFact) -> some View { SupervisorNote(f.title) }

    private func value(_ f: SupervisorFact) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            if let before = f.before { SupervisorNote("Now: \(before)") }
            HStack(alignment: .firstTextBaseline, spacing: 3) {
                if f.widens {
                    Image(systemName: "arrow.up.right").font(.system(size: 9, weight: .bold)).foregroundStyle(MarvinTheme.warning)
                        .accessibilityLabel("Wider than your latest tab:")
                }
                ExactText(text: ActText((f.before == nil ? "" : "Then: ") + f.text), isCode: f.isCode)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// Why the supervisor thinks so, one disclosure away.
@MainActor struct SupervisorGroundsDisclosure: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem

    var body: some View {
        let open = model.groundsShown.contains(item.id)
        VStack(alignment: .leading, spacing: 3) {
            Button {
                if open { model.groundsShown.remove(item.id) } else { model.groundsShown.insert(item.id) }
            } label: {
                HStack(spacing: 3) {
                    Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold))
                    Text("Grounds · \(item.grounds.count) (\(item.strongGroundCount) strong)").font(MarvinFont.detail)
                }
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(minHeight: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Grounds, \(item.grounds.count), \(item.strongGroundCount) strong")
            if open { SupervisorGroundsList(grounds: item.grounds).padding(.leading, 10) }
        }
    }
}

// MARK: - The buttons

/// The engine's buttons under an act. While it was not opened in full, the way to open it stands where consent will be.
@MainActor struct SupervisorConsentChips<More: View>: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let locked: Bool
    let review: () -> Void
    /// An edit opens a sheet; everything else is the engine's.
    var edit: (() -> Void)? = nil
    @ViewBuilder var more: () -> More

    var body: some View {
        let asks = SupervisorActChips(actions: item.actions, expanded: true)
        let first = asks.primaryId ?? asks.chips.first { $0.role == "consent" }?.id
        WrapLayout(spacing: 6, lineSpacing: 4) {
            if locked {
                Button("Read All of It First…", action: review)
                    .rowChip(.primary)
                    .help("You can say yes once all of it was on the screen.")
            }
            ForEach(asks.chips.filter { !(locked && $0.role == "consent") }) { a in
                ConsentButton(a.label, for: item.shownKey) {
                    if a.role == "edit", let edit { edit() } else { Task { await model.act(item, actionId: a.id) } }
                }
                .rowChip(a.id == first && !locked ? .primary : .neutral)
            }
            more()
            ForEach(asks.menu) { a in
                ConsentButton(a.label, for: item.shownKey) { Task { await model.act(item, actionId: a.id) } }.rowChip(.neutral)
            }
            if model.inFlight.contains(item.id) { ProgressView().controlSize(.mini) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        SupervisorItemRefusal(model: model, item: item)
    }
}

/// Why the engine did not take the click.
@MainActor struct SupervisorItemRefusal: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem

    var body: some View {
        if let why = model.itemErrors[item.id] {
            PaneNoticeStrip(notice: why,
                            onDismiss: { model.itemErrors[item.id] = nil })
                .padding(.horizontal, -10)
        }
    }
}

/// For a card with nothing to agree to.
@MainActor struct SupervisorDismissChip: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem

    var body: some View {
        if let d = item.actions.first(where: { $0.role == "dismiss" }) {
            ConsentButton(d.label, for: item.shownKey) { Task { await model.act(item, actionId: d.id) } }.rowChip(.neutral)
        }
    }
}

// MARK: - A card with a part that cannot be read

/// What could be read, and the rest as it came. It has no button that says yes: the user can say no, or answer in the tab.
@MainActor struct SupervisorBrokenCard: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool

    private var readable: [SupervisorActPart] { SupervisorCards.readable(item) { SupervisorTabTitle.known(id: $0, inbox: model.inbox) } }
    private var opened: Binding<Bool> {
        Binding(get: { model.expandedCards.contains(item.shownKey) },
                set: { if $0 { model.expandedCards.insert(item.shownKey) } else { model.expandedCards.remove(item.shownKey) } })
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            SupervisorCardHead(symbol: "exclamationmark.triangle", title: SupervisorCards.title(item),
                               line: item.tabTitle.map { "From the tab “\($0)”." }, enabled: enabled)
            SupervisorNote(SupervisorCards.brokenNote(item))
            if !readable.isEmpty { ExactAct(parts: readable, isOpen: opened) }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                SupervisorNote("Could not be read, as it came:")
                ExactAct(parts: item.broken + item.unread, isOpen: opened, label: "What could not be read")
            }
            SupervisorConsentChips(model: model, item: item, locked: false, review: {}) {
                if let id = item.sessionId { Button("Open Tab") { model.showTab(id) }.rowChip(.neutral) }
            }
        }
        .supervisorCard()
        .opacity(enabled ? 1 : 0.55)
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(SupervisorCards.title(item))
    }
}

// MARK: - The card

@MainActor struct SupervisorRightCard: View {
    let model: SupervisorModel
    let item: SupervisorInboxItem
    let enabled: Bool
    /// The act without the engine's shortening, once it was read.
    @State private var whole: SupervisorInboxItem.RawAct?
    @State private var unread: String?
    @State private var howOpen = false

    init(model: SupervisorModel, item: SupervisorInboxItem, enabled: Bool, whole: SupervisorInboxItem.RawAct? = nil) {
        self.model = model; self.item = item; self.enabled = enabled
        _whole = State(initialValue: whole)
    }

    private var isOpen: Bool { model.expandedCards.contains(item.shownKey) }
    private var isMissing: Bool { item.rawAct?.shortened != nil && whole == nil }

    /// What must have been on the screen before the user can say yes.
    private var parts: [SupervisorActPart] {
        guard let act = whole ?? item.rawAct else { return [] }
        let all = SupervisorCards.parts(act, tab: title)
        if SupervisorCards.isPlan(item) { return all.filter { $0.title != "Tab" } }
        switch item.queue?.kind {
        case "command": return [SupervisorActPart("The exact command", command?.command ?? act.summary, isCode: true)]
        // The words above say it, and the act is only the same terms again.
        case "mandate", "mandate-refused", "command-refused", "merge-refused", "guard-refused", "program": return item.queue?.text.isEmpty == true ? all : []
        default: return all
        }
    }

    private var command: SupervisorCommand? { item.queue.flatMap { SupervisorCommand($0.terms) } }
    /// The act in words, above its parts.
    private var said: ActText? {
        guard let act = item.rawAct.map(SupervisorAct.init), !act.isCommand, !parts.isEmpty, parts[0].title != "File", item.queue != nil, item.queue?.kind != "command" else { return nil }
        return ActText(act.words(tab: item.sessionId, title: title))
    }
    private var isCut: Bool { ActParts(parts).isCut || ActParts(item.unread).isCut || said?.isCut == true }
    private var locked: Bool { isMissing || (isCut && !isOpen) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            SupervisorCardHead(symbol: SupervisorCards.symbol(item), title: SupervisorCards.title(item),
                               line: SupervisorCards.asked(item), enabled: enabled)
            if let why = SupervisorCards.itsReason(item) { SupervisorNote("It says: \(why)") }
            content
            ExactUnread(parts: item.unread, isOpen: opened)
            if let unread {
                PaneNoticeStrip(notice: PaneNotice(kind: .error, headline: "The rest of it could not be read", detail: unread),
                                onAction: { Task { await readWhole() } })
                    .padding(.horizontal, -10)
            }
            if !item.grounds.isEmpty { SupervisorGroundsDisclosure(model: model, item: item) }
            SupervisorConsentChips(model: model, item: item, locked: locked && !SupervisorCards.onlyTells(item), review: open) { nextChip }
        }
        .supervisorCard()
        .opacity(enabled ? 1 : 0.55)
        .disabled(!enabled || model.inFlight.contains(item.id))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(SupervisorCards.title(item))
        .task(id: isOpen) { if isOpen, isMissing { await readWhole() } }
    }

    @ViewBuilder private var content: some View {
        if let card = item.queue {
            switch card.kind {
            case "mandate": mandate(card)
            case "command": commandTerms(card)
            case "grant":
                SupervisorFactList(facts: [SupervisorFact("Tab", item.tabTitle ?? item.sessionId.flatMap(title) ?? SupervisorCards.unknownTab)])
                actText
                sentences(card.text)
            default:
                if let label = card.label, SupervisorCards.next(item) == nil { subject(label) }
                sentences(card.text)
                if let extra = card.extra { warning(extra) }
                actText
            }
        } else {
            actText
        }
    }

    // MARK: Kinds

    @ViewBuilder private func mandate(_ card: SupervisorQueueCard) -> some View {
        subject(card.label ?? SupervisorLabels.category(card.terms["category"].text ?? ""))
        if let now = SupervisorCards.mandateLine(card.replacedTerms), let then = SupervisorCards.mandateLine(card.terms) {
            VStack(alignment: .leading, spacing: 2) {
                SupervisorNote("Now: \(now)")
                Text("Then: \(then)").font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        sentences(card.text)
        if let extra = card.extra { warning(extra) }
    }

    @ViewBuilder private func commandTerms(_ card: SupervisorQueueCard) -> some View {
        if let c = command {
            let old = SupervisorCommand(card.replacedTerms)
            let text = SupervisorCards.split(command: card.text)
            subject(c.name)
            if let old {
                SupervisorNote("It takes the place of your command with this name.")
                if old.command != c.command {
                    ExactAct(parts: [SupervisorActPart("What it runs now", old.command, isCode: true)], isOpen: opened)
                }
            }
            actText
            SupervisorFactList(facts: SupervisorCards.facts(c, replacing: old))
            if let extra = card.extra { warning(extra) }
            sentences(text.more)
            if !text.told.isEmpty {
                VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                    Button(howOpen ? "Hide How It Runs" : "Show How It Runs") { howOpen.toggle() }
                        .buttonStyle(.link)
                        .font(MarvinFont.detail)
                    if howOpen { sentences(text.told) }
                }
            }
        } else {
            // Terms this version cannot read: everything the engine said about them, and the act as it came.
            sentences(card.text)
            if let extra = card.extra { warning(extra) }
            actText
        }
    }

    // MARK: Parts

    private func subject(_ text: String) -> some View {
        Text(ActText.visible(text)).font(MarvinFont.label.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
            .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func sentences(_ lines: [String]) -> some View {
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: MarvinSpace.s) {
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    let words = SupervisorCards.plain(line, tab: title)
                    if line.hasPrefix("Never:") {
                        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                            Image(systemName: "lock").font(.system(size: 10, weight: .medium)).foregroundStyle(MarvinTheme.textMuted)
                                .accessibilityHidden(true)
                            SupervisorNote(words)
                        }
                    } else {
                        Text(words).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textPrimary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
    }

    private func warning(_ text: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
            Image(systemName: "exclamationmark.triangle.fill").font(.system(size: 10, weight: .semibold)).foregroundStyle(MarvinTheme.warning)
                .accessibilityHidden(true)
            Text(SupervisorCards.plain(text, tab: title)).font(MarvinFont.detail.weight(.medium)).foregroundStyle(MarvinTheme.textPrimary)
                .fixedSize(horizontal: false, vertical: true)
        }
        .accessibilityElement(children: .combine)
    }

    @ViewBuilder private var actText: some View {
        if let said { ExactText(text: said, isCode: false, isWhole: isOpen) }
        if !parts.isEmpty { ExactAct(parts: parts, isOpen: opened) }
        if isMissing, isOpen, unread == nil { SupervisorNote("Reading all of it…") }
    }

    @ViewBuilder private var nextChip: some View {
        switch SupervisorCards.next(item) {
        case .rights: Button("Open Rights") { model.openWorkspace(segment: .rights) }.rowChip(.primary)
        case .commands where SupervisorPages.entry(.commands) != nil:
            Button("Open Commands") { model.openWorkspace(page: .commands) }.rowChip(.primary)
        case .merge: Button("Open Merge") { model.openWorkspace(page: .merge) }.rowChip(.primary)
        case .queue: Button("Open Queue") { model.openWorkspace(page: .queue) }.rowChip(.primary)
        case .limits where SupervisorPages.entry(.machine) != nil:
            Button("Open Machine Limits") { model.openWorkspace(page: .machine) }.rowChip(.primary)
        case .tab(let id): Button("Open Tab") { model.showTab(id) }.rowChip(.primary)
        default:
            if let id = item.sessionId { Button("Open Tab") { model.showTab(id) }.rowChip(.neutral) }
        }
    }

    // MARK: Acts

    private func title(_ id: String) -> String? { SupervisorTabTitle.known(id: id, inbox: model.inbox) }

    private func open() {
        model.expandedCards.insert(item.shownKey)
        if isMissing { Task { await readWhole() } }
    }

    private var opened: Binding<Bool> {
        Binding(get: { isOpen && !isMissing }, set: { if $0 { open() } else { model.expandedCards.remove(item.shownKey) } })
    }

    /// A list carries only the start of a long plan. The rest is read here, and only the same act counts.
    private func readWhole() async {
        guard !model.offline, let pid = model.projectId, isMissing else { return }
        unread = nil
        do {
            let data = try await SupervisorService.shared.call("api/supervisor/inbox", query: [
                URLQueryItem(name: "projectId", value: pid), URLQueryItem(name: "id", value: item.id),
                URLQueryItem(name: "state", value: "all"), URLQueryItem(name: "whole", value: "1"),
            ])
            guard let act = SupervisorInboxItem.decodeList(data)?.first(where: { $0.id == item.id })?.rawAct,
                  act.shortened == nil, act.digest == item.rawAct?.digest else {
                unread = "The engine sent another text than the one on this card."
                return
            }
            whole = act
        } catch { unread = ErrorText.plain(error) }
    }
}
