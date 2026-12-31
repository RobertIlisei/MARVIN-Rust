// SupervisorPages — the pages behind the workspace's four parts, and how each
// is read (docs/design/supervisor-screens.md).
//
// One page is one file: `extension SupervisorPages { static var notes: Page? }`
// names its view, the line on the row that opens it, and what it reads. A page
// that is nil has no row, so nothing unfinished is ever seen.

import MARVINLogic
import SwiftUI

@MainActor struct SupervisorPageEntry {
    /// One line of state for the row; nil while nothing is known.
    var summary: (SupervisorModel) -> String? = { _ in nil }
    /// The page holds something only the user can settle.
    var needsUser: (SupervisorModel) -> Bool = { _ in false }
    let load: (SupervisorModel) async -> Void
    let view: (SupervisorModel) -> AnyView
}

@MainActor enum SupervisorPages {
    static func entry(_ page: SupervisorPage) -> SupervisorPageEntry? {
        switch page {
        case .report: return report
        case .log: return log
        case .queue: return queue
        case .merge: return merge
        case .backlog: return backlog
        case .commands: return commands
        case .notes: return notes
        case .texts: return texts
        case .machine: return machine
        case .reminders: return reminders
        case .web: return web
        case .rights: return nil
        }
    }

    static func built(in segment: SupervisorInspectorSegment) -> [SupervisorPage] {
        SupervisorPage.pages(in: segment).filter { entry($0) != nil }
    }
}

// MARK: - Reading and changing

extension SupervisorModel {
    /// Read one route again. The old answer stays while it is read, and beside the reason when it cannot be.
    func load(_ route: SupervisorRoute, query: [URLQueryItem] = []) async {
        switch route {
        case .mandates: await read(\.mandates, route, query, SupervisorMandates.read)
        case .grants: await read(\.grants, route, query, SupervisorGrants.read)
        case .decided:
            await read(\.decided, route, query, SupervisorDecision.readAll)
            await loadLastCheck()
        case .commands: await read(\.commands, route, query, SupervisorCommands.read)
        case .pull: await read(\.pull, route, query, SupervisorPull.read)
        case .templates: await read(\.templates, route, query, SupervisorTemplates.read)
        case .notes: await read(\.notes, route, query, SupervisorNotes.read)
        case .machine: await read(\.machine, route, query, SupervisorMachine.read)
        case .reminders: await read(\.reminders, route, query, SupervisorReminders.read)
        case .web: await read(\.web, route, query, SupervisorWeb.read)
        case .report: await read(\.report, route, query, SupervisorReport.read)
        }
    }

    private func read<T>(_ answer: ReferenceWritableKeyPath<SupervisorModel, SupervisorAnswer<T>>, _ route: SupervisorRoute,
                         _ query: [URLQueryItem], _ parse: (Data) -> T?) async {
        guard !offline, let pid = projectId else { return }
        do {
            let value = parse(try await SupervisorService.shared.read(route, projectId: pid, query: query))
            guard projectId == pid else { return }
            if let value { self[keyPath: answer] = .init(value) } else { self[keyPath: answer].problem = .silent }
        } catch {
            guard projectId == pid else { return }
            self[keyPath: answer].problem = problem(error)
        }
    }

    /// One act of the user's on a page. Nil when the engine took it, else its reason. A card it raised is in Needs you.
    func change(_ route: SupervisorRoute, _ body: (String) -> [String: Any]) async -> String? {
        guard !offline, let pid = projectId else { return nil }
        var why: String?
        do { try await SupervisorService.shared.change(route, body(pid)) }
        catch {
            let p = problem(error)
            why = p.detail ?? p.headline
        }
        await load(route)
        await refreshInbox()
        return why
    }

    func problem(_ error: Error) -> SupervisorProblem {
        switch error {
        case SupervisorServiceError.token(let path):
            tokenError = path
            return .refused("MARVIN couldn't read the supervisor token at \(path)")
        case SupervisorServiceError.refused(let status, let message, let code):
            return .of(status: status, message: message, code: code)
        default:
            return .silent
        }
    }

    /// What the part or page on screen shows. A part reads its pages too, for the line on each row.
    func refreshShown() async {
        if let page = openPage { await refresh(page); return }
        switch inspectorSegment {
        case .today: await load(.decided)
        case .rights: await refresh(.rights)
        case .work, .settings: break
        }
        for page in SupervisorPages.built(in: inspectorSegment) { await SupervisorPages.entry(page)?.load(self) }
    }

    func refresh(_ page: SupervisorPage) async {
        if page == .rights {
            await load(.mandates)
            await load(.grants)
            await load(.decided)
        } else {
            await SupervisorPages.entry(page)?.load(self)
        }
    }

    func wasRead(_ page: SupervisorPage) -> Bool {
        switch page {
        case .rights: return mandates.value != nil || decided.value != nil
        case .commands: return commands.value != nil
        case .notes: return notes.value != nil
        case .machine: return machine.value != nil
        case .report: return report.value != nil
        case .backlog: return pull.value != nil
        default: return false
        }
    }

    /// The check that the engine keeps. Without an answer the list stands without one, as before the first check.
    private func loadLastCheck() async {
        guard !offline, !auditing, let pid = projectId else { return }
        guard let kept = try? await SupervisorService.shared.lastAudit(projectId: pid), projectId == pid else { return }
        audit = kept
    }

    /// A line of the log leads to the mandate it was done under.
    func show(mandate id: String) {
        shownMandate = id
        openPage = nil
        inspectorSegment = .rights
    }

    /// The paid look at what it decided; the button says so.
    func checkDecisions() async {
        guard !offline, let pid = projectId, !auditing else { return }
        auditing = true
        auditError = nil
        defer { auditing = false }
        do {
            let found = try await SupervisorService.shared.audit(projectId: pid)
            guard projectId == pid else { return }
            audit = SupervisorAudit(findings: found.findings, costUsd: found.costUsd, path: found.path, at: SupervisorDates.iso(Date()))
            VoiceOver.announce(found.summary())
        } catch {
            let p = problem(error)
            auditError = p.detail ?? p.headline
        }
    }
}

// MARK: - The row that opens a page, and the page's head

@MainActor struct SupervisorPageRow: View {
    let model: SupervisorModel
    let page: SupervisorPage
    let entry: SupervisorPageEntry
    @State private var hovering = false

    var body: some View {
        let needs = entry.needsUser(model)
        Button { model.openPage = page } label: {
            HStack(spacing: MarvinSpace.m) {
                Image(systemName: page.symbol)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .frame(width: 16)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 1) {
                    Text(page.title).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1)
                    if let line = entry.summary(model) {
                        Text(line)
                            .font(MarvinFont.detail)
                            .foregroundStyle(needs ? MarvinTheme.warning : MarvinTheme.textMuted)
                            .lineLimit(1)
                            .truncationMode(.tail)
                    }
                }
                Spacer(minLength: 0)
                Image(systemName: "chevron.right")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .accessibilityHidden(true)
            }
            .padding(.horizontal, MarvinSpace.m)
            .padding(.vertical, MarvinSpace.s)
            .contentShape(Rectangle())
            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                .fill(hovering ? MarvinTheme.rowHover : .clear))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        // The row's own inset hangs outside, so its icon lines up with the text above.
        .padding(.horizontal, -MarvinSpace.m)
        .accessibilityLabel(page.title)
        .accessibilityValue(entry.summary(model) ?? "")
        .accessibilityHint("Opens the page")
    }
}

/// The rows of one part, under what the part shows itself.
@MainActor struct SupervisorPageRows: View {
    let model: SupervisorModel
    let segment: SupervisorInspectorSegment

    var body: some View {
        let pages = SupervisorPages.built(in: segment)
        if !pages.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                ForEach(pages, id: \.self) { page in
                    if let entry = SupervisorPages.entry(page) { SupervisorPageRow(model: model, page: page, entry: entry) }
                }
            }
        }
    }
}

/// Stands where the four parts stand, so the way back is where the way in was.
@MainActor struct SupervisorPageHead: View {
    let model: SupervisorModel
    let page: SupervisorPage

    var body: some View {
        HStack(spacing: MarvinSpace.s) {
            Button { model.openPage = nil } label: {
                HStack(spacing: 3) {
                    Image(systemName: "chevron.left").font(.system(size: 9, weight: .semibold))
                    Text(page.segment.title)
                }
            }
            .rowChip(.neutral)
            .fixedSize()
            .keyboardShortcut("[", modifiers: .command)
            .help("Back to \(page.segment.title) (⌘[ or Esc)")
            .accessibilityLabel("Back to \(page.segment.title)")
            Text(page.title)
                .font(MarvinFont.label.weight(.semibold))
                .foregroundStyle(MarvinTheme.textPrimary)
                .lineLimit(1)
                .accessibilityAddTraits(.isHeader)
            Spacer(minLength: 0)
        }
        .frame(height: 24)
    }
}
