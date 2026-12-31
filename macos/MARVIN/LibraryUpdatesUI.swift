// LibraryUpdatesUI — the part of the Skills and Plugins screens that is about
// newer versions (ADR-0154): a row's verbs and facts, and the sheets ("What's
// New", "Set Source", "Compare with a Repository"; the review of all that waits
// is in LibraryReviewSheet). Both panes use it, so that an update looks and
// works the same in both.

import MARVINLogic
import SwiftUI

/// What one pane needs beside the shared model: the open sheet and the outcome
/// of the last act.
@MainActor
@Observable
final class LibraryUpdateDesk {
    enum Sheet: Identifiable {
        case whatsNew(LibraryRow, project: String?)
        case source(LibraryRow, project: String?)
        case compare(project: String?)
        /// Everything that waits, by row id.
        case review([String], project: String?)

        var id: String {
            switch self {
            case .whatsNew(let row, _): return "new:\(row.id)"
            case .source(let row, _): return "source:\(row.id)"
            case .compare: return "compare"
            case .review: return "review"
            }
        }
    }

    /// "skill" or "plugin", also the engine's word for the kind.
    let one: String
    let model: LibraryUpdatesModel
    var sheet: Sheet?
    var notice: PaneNotice?
    /// A kept version waits for "yes, replace my changes".
    var askBack: (row: LibraryRow, kept: LibraryRow.Kept, project: String?)?

    /// What its source has no more waits for "yes, remove it".
    var askRemove: (row: LibraryRow, folder: URL?, project: String?)?

    init(one: String, model: LibraryUpdatesModel) {
        self.one = one
        self.model = model
    }

    // MARK: Notices

    func say(_ kind: PaneNotice.Kind, _ headline: String, _ detail: String? = nil) {
        let n = PaneNotice(kind: kind, headline: headline, detail: detail)
        MarvinMotion.with { notice = n }
        guard case .auto(let seconds) = n.dismissal else { return }
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(seconds))
            withAnimation { if self.notice == n { self.notice = nil } }
        }
    }

    private func failed(_ headline: String, _ error: Error) {
        guard !BenignCancellation.matches(error) else { return }
        say(.error, headline, ErrorText.plain(error))
    }

    // MARK: Acts from the list

    func check(project: String?) {
        Task {
            do { try await model.check(project: project) } catch { failed("Could not look for updates", error) }
        }
    }

    /// `refresh` reads the pane's own list again: names and descriptions may
    /// have changed.
    func updateAll(_ rows: [LibraryRow], project: String?, refresh: @escaping () async -> Void) {
        Task {
            let run = await model.installAll(rows, project: project)
            let end = run.outcome(one: one)
            // What was left out is a list to read, so it stays on screen.
            say(run.isClean ? .success : .warning, end.headline, end.detail)
            await refresh()
        }
    }

    func confirm(_ rows: [LibraryRow], project: String?) {
        guard !rows.isEmpty else { return }
        Task {
            do {
                let n = try await model.confirmSources(rows.map(\.id), project: project)
                say(.success, "Recorded \(n) source\(n == 1 ? "" : "s").")
                try await model.check(rows.map(\.id), project: project)
            } catch { failed("Could not record the source", error) }
        }
    }

    func goBack(_ row: LibraryRow, to kept: LibraryRow.Kept, replaceMine: Bool = false, project: String?, refresh: @escaping () async -> Void) {
        if row.local != .clean, !replaceMine {
            askBack = (row, kept, project)
            return
        }
        Task {
            do {
                try await model.goBack(row.id, to: kept.id, replaceMine: replaceMine, project: project)
                say(.success, "\(row.name) is back at \(kept.version.name ?? "the version before").", "The version you left is skipped.")
                await refresh()
            } catch { failed("Could not go back", error) }
        }
    }

    /// Said yes to in the question before it (`askRemove`).
    func remove(_ row: LibraryRow, folder: URL?, project: String?, refresh: @escaping () async -> Void) {
        Task {
            do {
                try await model.remove(row, folder: folder, project: project)
                say(.success, "Removed \(row.name).", row.kind == "plugin" ? nil : "It is in the Trash.")
                await refresh()
            } catch { failed("Could not remove \(row.name)", error) }
        }
    }

    func set(_ row: LibraryRow, auto: Bool? = nil, hold: Bool? = nil, skip: String? = nil, project: String?) {
        Task {
            do { try await model.set(row.id, auto: auto, hold: hold, skip: skip, project: project) }
            catch { failed("Could not change \(row.name)", error) }
        }
    }

    // MARK: A row

    /// The verbs and facts about versions for one installed entry. `folder` is a
    /// skill's own, for the Trash.
    func dress(_ item: inout PaneLibraryItem, row: LibraryRow?, fetched: String?, project: String?, folder: URL? = nil, refresh: @escaping () async -> Void) {
        guard let row else { return }
        item.busy = item.busy || model.busy.contains(row.id)
        item.updateLine = row.line(fetched: fetched)
        item.updateSentence = row.update.sentence(fetched: fetched)
        item.row = row
        item.proposalLine = row.proposalSentence
        if item.entry.failure != nil { item.remedy = "Choose What's New to try again." }
        let idle = model.isIdle
        func verb(_ id: String, _ title: String, _ symbol: String, main: Bool = false, menu: Bool = true, _ help: String? = nil,
                  _ act: @escaping () -> Void) -> PaneRowItem {
            PaneRowItem(id: id, title: title, systemImage: symbol, role: main ? .primary : .normal, enabled: idle, help: help, menuOnly: menu, perform: act)
        }
        var actions: [PaneRowItem] = []
        let waits = row.state == .update || row.state == .skipped
        if waits {
            actions.append(verb("update", "What's New\u{2026}", "arrow.up.circle", main: row.state == .update, menu: row.state == .skipped,
                                "See what the new version changes. Nothing is installed before you say so.") { [weak self] in
                self?.sheet = .whatsNew(row, project: project)
            })
            item.actionNote = row.state == .update ? "It shows what would change first. A new version counts at the latest from a tab's next message." : nil
        }
        if row.proposalSentence != nil {
            actions.append(verb("confirm", "Confirm This Source", "checkmark.circle", main: true, menu: false, row.proposalWhy) { [weak self] in
                self?.confirm([row], project: project)
            })
        }
        item.actions = actions + item.actions
        if row.state != .linked, !row.hasSource {
            item.actions.append(verb("source", "Set Source\u{2026}", "link", menu: row.proposalSentence != nil,
                                     "Say where this \(one) comes from, so that MARVIN can look for new versions.") { [weak self] in
                self?.sheet = .source(row, project: project)
            })
        }
        for kept in row.kept {
            let name = kept.version.name ?? "the version of \(FriendlyDate.day(kept.at))"
            item.actions.append(verb("back", "Go Back to \(name)", "arrow.uturn.backward",
                                     "MARVIN kept it on \(FriendlyDate.day(kept.at)).") { [weak self] in
                self?.goBack(row, to: kept, project: project, refresh: refresh)
            })
        }
        if let note = row.goneNote {
            item.notes.append(note)
            item.facts.removeAll { $0.label == "To remove it" }
            item.actions.insert(contentsOf: [
                verb("hold", "Stop Asking", "bell.slash", menu: false, "MARVIN keeps your copy and does not ask its source again.") { [weak self] in
                    self?.set(row, hold: true, project: project)
                },
                verb("remove", "Remove\u{2026}", "trash", menu: false, "It asks you first.") { [weak self] in
                    self?.askRemove = (row, folder, project)
                },
            ], at: 0)
        } else if row.hasSource {
            if row.state == .update, let tree = row.tree {
                item.actions.append(verb("skip", "Skip This Version", "forward.end", "Say nothing until there is a newer one.") { [weak self] in
                    self?.set(row, skip: tree, project: project)
                })
            } else if row.state == .skipped {
                item.actions.append(verb("skip", "Stop Skipping This Version", "backward.end") { [weak self] in
                    self?.set(row, skip: "", project: project)
                })
            }
            item.actions.append(verb("hold", row.hold ? (row.reason == nil ? "Show New Versions Again" : "Ask Its Source Again") : "Stay on This Version", row.hold ? "pin.slash" : "pin") { [weak self] in
                self?.set(row, hold: !row.hold, project: project)
            })
            // A project's own skill is a file of that project: only the user updates it.
            if !row.isProjects {
                item.actions.append(verb("auto", row.auto ? "Ask Before Every Update" : "Update by Itself", row.auto ? "hand.raised" : "bolt",
                                         "By itself, it still asks when something deserves a look or when you changed it.") { [weak self] in
                    self?.set(row, auto: !row.auto, project: project)
                })
            }
        }

        var facts: [PaneLibraryFact] = []
        if let source = row.source {
            facts.append(PaneLibraryFact(label: "Source", value: LibraryRow.address(source.label), mono: source.url != nil))
        } else if let sentence = row.proposalSentence {
            facts.append(PaneLibraryFact(label: "Source", value: [sentence, row.proposalWhy, "Confirm it to look for updates."].compactMap { $0 }.joined(separator: " ")))
        } else {
            facts.append(PaneLibraryFact(label: "Source", value: row.standing))
        }
        if let here = row.from.long() { facts.append(PaneLibraryFact(label: "Installed", value: here)) }
        if row.hasSource {
            facts.append(PaneLibraryFact(label: "Updates", value: row.standing + (row.auto ? ". Updates by itself" : "")))
        }
        if let said = row.byItself { facts.append(PaneLibraryFact(label: "By itself", value: said)) }
        if row.state == .update, !row.attention.isEmpty {
            facts.append(PaneLibraryFact(label: "Look at", value: LibraryAttention.list(row.attention), caution: true))
        }
        if row.hasSource, row.local == .changed {
            facts.append(PaneLibraryFact(label: "Changed", value: "You changed the copy on this Mac. An update asks before it replaces it.", caution: true))
        }
        item.facts = facts + item.facts
    }

    /// The groups' actions and notes in Updates.
    func extras(project: String?) -> [String: PaneLibraryGroupExtra] {
        let proposed = model.state.proposed(one)
        return [
            "proposed": PaneLibraryGroupExtra(
                note: "MARVIN found on this Mac where these seem to come from. Confirm it, and MARVIN looks there for new versions.",
                actionTitle: proposed.count > 1 ? "Confirm All" : nil,
                actionHelp: "Record all \(proposed.count) of these sources. Nothing is installed.",
                action: { [weak self] in self?.confirm(proposed, project: project) }),
        ]
    }
}

// MARK: - The sheets

extension View {
    /// The sheets and the question of one pane. `refresh` reads its list again.
    func libraryUpdateSheets(_ desk: LibraryUpdateDesk, refresh: @escaping () async -> Void) -> some View {
        modifier(LibraryUpdateSheets(desk: desk, refresh: refresh))
    }
}

@MainActor private struct LibraryUpdateSheets: ViewModifier {
    @Bindable var desk: LibraryUpdateDesk
    let refresh: () async -> Void
    private var removal: LibraryRemoval? { desk.askRemove.map { LibraryRemoval.of($0.row) } }

    func body(content: Content) -> some View {
        content
            .sheet(item: $desk.sheet) { sheet in
                switch sheet {
                case .whatsNew(let row, let project):
                    LibraryWhatsNewSheet(row: row, project: project, desk: desk, refresh: refresh)
                case .source(let row, let project):
                    LibraryAddressSheet(desk: desk, row: row, project: project)
                case .compare(let project):
                    LibraryAddressSheet(desk: desk, row: nil, project: project)
                case .review(let ids, let project):
                    LibraryReviewSheet(ids: ids, project: project, desk: desk, refresh: refresh)
                }
            }
            .alert("Replace the copy you changed?", isPresented: Binding(get: { desk.askBack != nil }, set: { if !$0 { desk.askBack = nil } })) {
                Button("Cancel", role: .cancel) { desk.askBack = nil }
                Button("Go Back") {
                    guard let ask = desk.askBack else { return }
                    desk.askBack = nil
                    desk.goBack(ask.row, to: ask.kept, replaceMine: true, project: ask.project, refresh: refresh)
                }
            } message: {
                Text("The copy on this Mac may hold your own changes. MARVIN keeps it, so you can return to it.")
            }
            .alert(removal?.title ?? "", isPresented: Binding(get: { desk.askRemove != nil }, set: { if !$0 { desk.askRemove = nil } })) {
                Button("Cancel", role: .cancel) { desk.askRemove = nil }
                Button(removal?.button ?? "Remove", role: .destructive) {
                    guard let ask = desk.askRemove else { return }
                    desk.askRemove = nil
                    desk.remove(ask.row, folder: ask.folder, project: ask.project, refresh: refresh)
                }
            } message: {
                Text(removal?.text ?? "")
            }
    }
}

/// What a new version changes, and the user's yes to exactly that.
@MainActor struct LibraryWhatsNewSheet: View {
    let row: LibraryRow
    let project: String?
    let desk: LibraryUpdateDesk
    let refresh: () async -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var shown: LibraryPreview?
    @State private var problem: String?
    /// Something changed after it was shown; the new content is on screen now.
    @State private var movedNote = false
    @State private var working = false

    /// The snapshot harness shows a fixed answer.
    init(row: LibraryRow, project: String?, desk: LibraryUpdateDesk, refresh: @escaping () async -> Void, seed: LibraryPreview? = nil) {
        self.row = row; self.project = project; self.desk = desk; self.refresh = refresh
        _shown = State(initialValue: seed)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: "What's new in \(row.name)", symbol: "arrow.up.circle", message: message)
            if movedNote {
                PaneNoticeStrip(notice: PaneNotice(kind: .warning, headline: "It changed after you opened it.", detail: "Nothing was installed. This is the newest version now."))
            }
            if let shown {
                ScrollView { LibraryChanges(shown: shown).padding(MarvinSpace.l) }
                    .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            } else if let problem {
                PaneEmptyView(state: PaneEmptyState(headline: "Could not fetch the new version", hint: problem, symbol: "exclamationmark.triangle"),
                              actionTitle: "Try Again") { Task { await load() } }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                PaneLoadingView(label: "Fetching the new version. Nothing is installed.")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            if shown != nil, let problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.danger).fixedSize(horizontal: false, vertical: true)
            }
            if let question = shown?.question {
                Label(question, systemImage: "pencil.circle")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary).fixedSize(horizontal: false, vertical: true)
            }
            footer
        }
        .padding(MarvinSpace.sheet)
        .frame(minWidth: 600, idealWidth: 760, minHeight: 460, idealHeight: 620)
        .task { if shown == nil { await load() } }
    }

    private var message: String {
        guard let shown else { return "From \(LibraryRow.address(row.source?.label ?? ""))" }
        let from = shown.from.long() ?? "an unknown version"
        let to = shown.to.long() ?? "the newest version"
        return "From \(from) to \(to). \(LibraryRow.address(shown.source))"
    }

    // MARK: Buttons

    private var footer: some View {
        MarvinSheetFooter(leading: {
            if working { ProgressView().controlSize(.small).accessibilityLabel("Working") }
        }, actions: {
            Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
            if let shown {
                if shown.question != nil {
                    // Keeping mine means: do not offer this version again.
                    Button("Keep Mine") { keepMine(shown) }.disabled(working)
                    ConsentButton("Take the New Version", for: shown.tree) { Task { await install(shown, replaceMine: true) } }
                        .disabled(working)
                } else {
                    ConsentButton("Install This Version", for: shown.tree) { Task { await install(shown, replaceMine: false) } }
                        .buttonStyle(.borderedProminent)
                        .disabled(working || shown.tree == shown.base)
                }
            }
        })
    }

    private func load() async {
        problem = nil
        do {
            let p = try await desk.model.preview(row.id, project: project)
            shown = p
        } catch {
            guard !BenignCancellation.matches(error) else { return }
            problem = ErrorText.plain(error)
        }
    }

    private func install(_ p: LibraryPreview, replaceMine: Bool) async {
        working = true
        defer { working = false }
        problem = nil
        do {
            try await desk.model.install(p, replaceMine: replaceMine, project: project)
            dismiss()
            desk.say(.success, "Updated \(row.name).", "It counts at the latest from a tab's next message.")
            await refresh()
        } catch let refusal as LibraryUpdatesModel.Refusal where refusal.asksForAnotherLook {
            shown = nil
            await load()
            movedNote = shown != nil
        } catch {
            problem = ErrorText.plain(error)
        }
    }

    private func keepMine(_ p: LibraryPreview) {
        desk.set(row, skip: p.tree, project: project)
        dismiss()
    }
}

/// All of what a new version would change: what deserves a look first, then the
/// files, then their text.
@MainActor struct LibraryChanges: View {
    let shown: LibraryPreview
    @State private var openText: String?

    init(shown: LibraryPreview) {
        self.shown = shown
        _openText = State(initialValue: shown.texts.first?.path)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            if !shown.attention.isEmpty { attention }
            files
            ForEach(shown.texts) { text($0) }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        // Another version starts with its first text open.
        .onChange(of: shown.tree) { openText = shown.texts.first?.path }
    }

    private func heading(_ title: String) -> some View {
        Text(title).font(MarvinFont.headline).foregroundStyle(MarvinTheme.textPrimary).accessibilityAddTraits(.isHeader)
    }

    /// Apart from the text, and before it: what runs, reaches out or allows more.
    private var attention: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.s) {
                Image(systemName: "exclamationmark.triangle").foregroundStyle(MarvinTheme.warning).accessibilityHidden(true)
                heading("Look at this first")
            }
            ForEach(shown.groups, id: \.kind) { group in
                VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                    Text(LibraryAttention.word(group.kind).capitalizedFirst).font(MarvinFont.label.weight(.semibold)).foregroundStyle(MarvinTheme.textPrimary)
                    Text(LibraryAttention.meaning(group.kind)).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    ForEach(Array(group.points.enumerated()), id: \.offset) { _, point in
                        // The names come from the repository: shown as plain text.
                        Text(verbatim: point.line)
                            .font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textPrimary)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                }
            }
        }
        .padding(MarvinSpace.l)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous).fill(MarvinTheme.warning.opacity(0.08)))
    }

    private var files: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            heading(shown.filesLine)
            ForEach(Array(shown.files.prefix(100).enumerated()), id: \.offset) { _, file in
                HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                    Text(file.change == "added" ? "New" : file.change == "removed" ? "Removed" : "Changed")
                        .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).frame(width: 64, alignment: .leading)
                    Text(verbatim: file.path).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textPrimary)
                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
                .accessibilityElement(children: .combine)
            }
            if shown.files.count > 100 {
                Text("and \(shown.files.count - 100) more").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            }
        }
    }

    /// One file's difference. The first is open: it is the text the assistant follows.
    private func text(_ t: LibraryPreview.Text) -> some View {
        let isOpen = openText == t.path
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                openText = isOpen ? nil : t.path
            } label: {
                HStack(spacing: MarvinSpace.s) {
                    Image(systemName: isOpen ? "chevron.down" : "chevron.right").font(.system(size: MarvinIcon.small, weight: .semibold))
                        .accessibilityHidden(true)
                    Text(verbatim: t.path).font(MarvinFont.code).lineLimit(1).truncationMode(.middle)
                    Spacer(minLength: MarvinSpace.m)
                    Text("+\(t.added) \u{2212}\(t.removed)").font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textMuted)
                }
                .frame(minHeight: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(t.path), \(t.added) lines added, \(t.removed) removed")
            .accessibilityValue(isOpen ? "expanded" : "collapsed")
            if isOpen {
                LibraryTextDifference(text: t.text)
                if t.cut {
                    Text("There is more than fits here. Open the source to read all of it.")
                        .font(MarvinFont.label).foregroundStyle(MarvinTheme.warning).padding(.top, MarvinSpace.s)
                }
            }
        }
    }
}

/// A file's changed lines, or the engine's text when it cannot be read as a diff.
@MainActor private struct LibraryTextDifference: View {
    let text: String

    private struct Line: Identifiable {
        let id: Int
        let header: String?
        let line: UnifiedDiffLine?
    }

    private var lines: [Line]? {
        guard let diff = UnifiedDiff.parse(text) else { return nil }
        var out: [Line] = []
        for hunk in diff.hunks {
            out.append(Line(id: out.count, header: hunk.header, line: nil))
            for line in hunk.lines { out.append(Line(id: out.count, header: nil, line: line)) }
        }
        return out
    }

    var body: some View {
        if let lines {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(lines) { l in
                    if let header = l.header {
                        DiffHunkBar(header: header) { EmptyView() }
                    } else if let line = l.line {
                        DiffLineRow(kind: line.kind, text: line.text, number: line.newNumber ?? line.oldNumber, showsNumbers: true)
                    }
                }
            }
        } else {
            Text(verbatim: text).font(MarvinFont.codeSmall).foregroundStyle(MarvinTheme.textPrimary).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}

/// One address: where one entry comes from, or a repository to compare with.
@MainActor struct LibraryAddressSheet: View {
    let desk: LibraryUpdateDesk
    /// nil compares every entry without a source.
    let row: LibraryRow?
    let project: String?

    init(desk: LibraryUpdateDesk, row: LibraryRow?, project: String?) {
        self.desk = desk; self.row = row; self.project = project
    }

    @Environment(\.dismiss) private var dismiss
    @State private var url = ""
    @State private var working = false
    @State private var problem: String?

    private var typed: String { url.trimmingCharacters(in: .whitespacesAndNewlines) }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: row.map { "Set where \($0.name) comes from" } ?? "Compare with a repository",
                message: row == nil
                    ? "MARVIN looks in the repository for the \(desk.one)s that have no source. A match is a proposal for you to confirm; nothing is installed."
                    : "Paste the Git address of its folder. MARVIN looks there for new versions and installs nothing until you say so.")
            TextField(row == nil ? "https://github.com/owner/repo" : "https://github.com/owner/repo/tree/main/\(desk.one)s/\(row?.name ?? "")", text: $url)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("Repository address")
                .onSubmit { Task { await go() } }
            if let problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.danger).fixedSize(horizontal: false, vertical: true)
            }
            MarvinSheetFooter(leading: {
                if working { ProgressView().controlSize(.small).accessibilityLabel("Working") }
            }, actions: {
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button(row == nil ? "Compare" : "Set Source") { Task { await go() } }
                    .buttonStyle(.borderedProminent)
                    .disabled(working || typed.isEmpty)
            })
        }
        .marvinSheet(width: 520)
    }

    private func go() async {
        guard !typed.isEmpty, !working else { return }
        working = true
        defer { working = false }
        problem = nil
        do {
            if let row {
                try await desk.model.setSource(row.id, url: typed, project: project)
                try await desk.model.check([row.id], project: project)
                // An address without the entry in it stays open to be corrected.
                if let after = desk.model.row(row.id), [.gone, .refused].contains(after.state) {
                    problem = after.reason ?? "It is not there."
                    return
                }
                dismiss()
                desk.say(.success, "Source set for \(row.name).")
            } else {
                let found = try await desk.model.compare(url: typed, project: project)
                guard found > 0 else {
                    problem = "It has none of the \(desk.one)s without a source."
                    return
                }
                dismiss()
                desk.say(.success, "Found \(found) in that repository.", "They are under Sources to confirm.")
            }
        } catch {
            guard !BenignCancellation.matches(error) else { return }
            problem = ErrorText.plain(error)
        }
    }
}

private extension String {
    /// "new addresses" → "New addresses"; the rest keeps its case ("MCP servers").
    var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}

// MARK: - Settings

/// The one switch about looking (Settings, General).
@MainActor struct LibraryUpdatesSettingsRow: View {
    @State private var model = LibraryUpdatesModel.shared
    @State private var problem: String?

    var body: some View {
        Toggle("Look for updates of skills and plugins", isOn: Binding(get: { model.state.look }, set: { set($0) }))
            .task { await model.load(project: model.project) }
        Text("Once a day MARVIN asks the addresses your skills and plugins came from whether there is a newer version. It sends nothing about you or your project and installs nothing.")
            .font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).fixedSize(horizontal: false, vertical: true)
        if let problem {
            Label("Couldn't save this setting. \(problem)", systemImage: "exclamationmark.triangle.fill")
                .font(MarvinFont.label).foregroundStyle(MarvinTheme.danger).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func set(_ on: Bool) {
        Task { @MainActor in
            do { try await model.setLook(on); problem = nil } catch { problem = ErrorText.plain(error) }
        }
    }
}
