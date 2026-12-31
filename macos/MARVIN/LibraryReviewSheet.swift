// LibraryReviewSheet — every skill or plugin with a newer version in one sheet
// (ADR-0154): what is new in each in plain words, its whole difference behind a
// fold, a tick, and one button that installs what is ticked. The rules are in
// MARVINLogic/LibraryReview.

import MARVINLogic
import SwiftUI

@MainActor struct LibraryReviewSheet: View {
    /// The rows that waited when it was opened, by id. What each is comes from
    /// the model, so a version that moves on is shown as it is now.
    let ids: [String]
    let project: String?
    let desk: LibraryUpdateDesk
    let refresh: () async -> Void

    @Environment(\.dismiss) private var dismiss
    /// nil while MARVIN still asks what is new.
    @State private var ticks: LibraryTicks?
    @State private var open: Set<String> = []
    @State private var shown: [String: LibraryPreview] = [:]
    @State private var problems: [String: String] = [:]
    @State private var notice: PaneNotice?
    @State private var working = false

    /// The snapshot harness shows a fixed answer, with that row open.
    init(ids: [String], project: String?, desk: LibraryUpdateDesk, refresh: @escaping () async -> Void, seed: LibraryPreview? = nil) {
        self.ids = ids; self.project = project; self.desk = desk; self.refresh = refresh
        guard let seed else { return }
        _open = State(initialValue: [seed.id])
        _shown = State(initialValue: [seed.id: seed])
    }

    private var rows: [LibraryRow] { ids.compactMap(desk.model.row).filter { $0.state == .update } }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: "Review new versions", symbol: "arrow.up.circle",
                              message: "Only what you tick is installed, exactly as it is shown here. MARVIN keeps the copy it replaces, and Go Back brings it back.")
            if let notice { PaneNoticeStrip(notice: notice, detailLines: nil, onDismiss: { self.notice = nil }) }
            if ticks != nil, rows.isEmpty {
                PaneEmptyView(state: PaneEmptyState(headline: "Nothing waits any more", hint: "Close this and look at the list.", symbol: "checkmark.circle"))
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if let ticks {
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: MarvinSpace.xl) {
                        ForEach(LibraryReview.groups(rows), id: \.group) { group($0.group, $0.rows, ticks) }
                    }
                    .padding(MarvinSpace.l)
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            } else {
                PaneLoadingView(label: "Looking at what is new. Nothing is installed.")
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            footer
        }
        .padding(MarvinSpace.sheet)
        .frame(minWidth: 600, idealWidth: 760, minHeight: 460, idealHeight: 640)
        .interactiveDismissDisabled(working)
        .task { await begin() }
    }

    // MARK: Groups

    private func group(_ group: LibraryReview.Group, _ rows: [LibraryRow], _ ticks: LibraryTicks) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            VStack(alignment: .leading, spacing: MarvinSpace.xxs) {
                if group == .mine {
                    heading(group, rows.count)
                } else {
                    // One tick for all of them; a dash when only some are.
                    Toggle(sources: rows.map { tick($0) }, isOn: \.self) { heading(group, rows.count) }
                        .toggleStyle(.checkbox)
                        .disabled(working)
                        .accessibilityLabel("All of \(group.title), \(rows.count)")
                }
                Text(group.note).font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, group == .mine ? 0 : Self.indent)
            }
            ForEach(rows) { row($0, group, ticks) }
        }
    }

    private static let indent: CGFloat = 20

    private func heading(_ group: LibraryReview.Group, _ n: Int) -> some View {
        Text("\(group.title) (\(n))").font(MarvinFont.headline).foregroundStyle(MarvinTheme.textPrimary)
            .fixedSize(horizontal: false, vertical: true).accessibilityAddTraits(.isHeader)
    }

    private func tick(_ row: LibraryRow) -> Binding<Bool> {
        Binding(get: { ticks?.isOn(row) == true }, set: { ticks?.set(row, to: $0) })
    }

    // MARK: A row

    private func row(_ row: LibraryRow, _ group: LibraryReview.Group, _ ticks: LibraryTicks) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            MarvinDivider()
            if group == .mine {
                name(row)
            } else {
                Toggle(isOn: tick(row)) { name(row) }.toggleStyle(.checkbox).disabled(working)
            }
            VStack(alignment: .leading, spacing: MarvinSpace.xs) {
                ForEach(LibraryReview.words(row), id: \.self) { words in
                    // Names from the repository are in it: shown as plain text.
                    Text(verbatim: words).font(MarvinFont.label).foregroundStyle(MarvinTheme.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if group == .mine { choice(row) }
                if case .failed(let why) = desk.model.update(of: row) {
                    Label(why, systemImage: "exclamationmark.triangle.fill").font(MarvinFont.label).foregroundStyle(MarvinTheme.danger)
                        .fixedSize(horizontal: false, vertical: true)
                }
                fold(row)
            }
            .padding(.leading, group == .mine ? 0 : Self.indent)
        }
    }

    private func name(_ row: LibraryRow) -> some View {
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) { title(row); move(row) }
            VStack(alignment: .leading, spacing: MarvinSpace.xxs) { title(row); move(row) }
        }
    }

    private func title(_ row: LibraryRow) -> some View {
        Text(verbatim: row.name).font(MarvinFont.code.weight(.semibold)).foregroundStyle(MarvinTheme.textPrimary).lineLimit(1).truncationMode(.middle)
    }

    private func move(_ row: LibraryRow) -> some View {
        Text(verbatim: row.update.line(fetched: nil) ?? "").font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted).lineLimit(1)
    }

    /// The user's own copy: MARVIN asks for each, and nothing is chosen before.
    private func choice(_ row: LibraryRow) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            Text(row.local == .changed ? "You changed your copy." : "MARVIN cannot tell whether you changed your copy.")
                .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            WrapLayout(spacing: MarvinSpace.m, lineSpacing: MarvinSpace.s) {
                Toggle("Take the new one", isOn: tick(row)).toggleStyle(.checkbox).font(MarvinFont.label)
                Button("Keep Mine") { desk.set(row, skip: row.tree, project: project) }.chip(.neutral)
                    .help("MARVIN says nothing until there is a newer version.")
            }
            .disabled(working)
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func fold(_ row: LibraryRow) -> some View {
        let isOpen = open.contains(row.id)
        Button {
            if isOpen { open.remove(row.id) } else { open.insert(row.id); Task { await load(row) } }
        } label: {
            HStack(spacing: MarvinSpace.s) {
                Image(systemName: isOpen ? "chevron.down" : "chevron.right").font(.system(size: MarvinIcon.small, weight: .semibold))
                    .accessibilityHidden(true)
                Text(isOpen ? "Hide the difference" : "Show the difference").font(MarvinFont.label)
            }
            .foregroundStyle(MarvinTheme.textMuted)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(working)
        .accessibilityLabel("\(isOpen ? "Hide" : "Show") the difference of \(row.name)")
        if isOpen {
            if let seen = shown[row.id], seen.tree == row.tree {
                LibraryChanges(shown: seen).padding(.vertical, MarvinSpace.s)
            } else if let problem = problems[row.id] {
                Label(problem, systemImage: "exclamationmark.triangle.fill").font(MarvinFont.label).foregroundStyle(MarvinTheme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                Button("Try Again") { Task { await load(row) } }.chip(.neutral)
            } else {
                PaneLoadingView(label: "Fetching it. Nothing is installed.")
            }
        }
    }

    // MARK: Buttons

    private var footer: some View {
        let going = ticks?.going(rows) ?? []
        return MarvinSheetFooter(leading: {
            if working {
                ProgressView().controlSize(.small).accessibilityHidden(true)
                Text(desk.model.bulk.map { "Updating \(min($0.done + 1, $0.total)) of \($0.total)\u{2026}" } ?? "Updating\u{2026}")
                    .font(MarvinFont.label).foregroundStyle(MarvinTheme.textMuted)
            }
        }, actions: {
            Button("Close", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction).disabled(working)
            ConsentButton("Update \(going.count)", for: going.map { "\($0.id) \($0.tree ?? "")" }) { Task { await install(going) } }
                .buttonStyle(.borderedProminent)
                .disabled(working || going.isEmpty)
        })
    }

    // MARK: Acts

    /// What an engine before this one found names only the kinds: it is asked
    /// once more, so that the sheet can say what is new.
    private func begin() async {
        guard ticks == nil else { return }
        if LibraryReview.lacksWords(rows) {
            do { try await desk.model.check(ids, project: project) } catch {
                guard !BenignCancellation.matches(error) else { return }
                notice = PaneNotice(kind: .warning, headline: "Could not look at everything again.", detail: ErrorText.plain(error))
            }
        }
        ticks = LibraryTicks(rows)
    }

    private func load(_ row: LibraryRow) async {
        problems[row.id] = nil
        do {
            let fetched = try await desk.model.preview(row.id, project: project)
            shown[row.id] = fetched
            // It is not what the row says any more: the row follows, unticked.
            if !LibraryReview.mayGo(row, fetched) { await desk.model.load(project: project) }
        } catch {
            guard !BenignCancellation.matches(error) else { return }
            problems[row.id] = ErrorText.plain(error)
        }
    }

    private func install(_ going: [LibraryRow]) async {
        guard !working else { return }
        working = true
        defer { working = false }
        notice = nil
        let run = await desk.model.installReviewed(going, project: project)
        let end = run.outcome(one: desk.one)
        let next = run.updated > 0 ? "It counts at the latest from a tab's next message." : nil
        await refresh()
        if rows.isEmpty {
            dismiss()
            desk.say(run.isClean ? .success : .warning, end.headline, end.detail ?? next)
        } else {
            notice = PaneNotice(kind: run.isClean ? .success : .warning, headline: end.headline, detail: end.detail ?? next)
        }
    }
}
