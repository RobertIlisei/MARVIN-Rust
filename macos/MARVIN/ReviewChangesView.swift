// ReviewChangesView — VS Code / Cursor-style review of agent edits (ADR-0034).
//
// The sidecar checkpoints every file's pre-image the first time an agent
// Edit / Write / NotebookEdit touches it in a session. This surface is
// the client of the /api/changes/* family built on those checkpoints:
//
//   • ChangesService        — list / per-file hunks / accept-reject calls.
//   • ReviewChangesScreen    — the diff editor: changed files left, a
//                             side-by-side (original | modified) diff right
//                             with line numbers, per-hunk ✓/✗ + per-file
//                             and all-file actions. A Split/Inline toggle
//                             switches between two-column and unified views.
//   • ReviewChangesWindow    — hosts the screen in its OWN large resizable
//                             window (not a sheet clamped to the chat pane),
//                             so the review surface matches the editor diff
//                             of VS Code / Cursor.
//   • AgentChangesStrip     — the live "N files changed" chip that sits
//                             above the chat input while edits stream.
//
// Distinct from SourceControlView on purpose: that pane reviews the git
// working tree vs HEAD (the user's whole world); this reviews ONLY what
// the agent changed since the user last accepted, against pre-agent
// baselines — rejecting here restores the user's uncommitted state, not
// HEAD. (See ADR-0034 for why git discard is the wrong revert.)

import MARVINLogic
import SwiftUI

// MARK: - Cross-window notification

extension Notification.Name {
    /// Posted by ReviewChangesModel after every successful accept/reject.
    /// ChatPreviewView listens so its "N files changed" strip stays honest
    /// even though the review now lives in a separate window. (The model's
    /// onMutate callback only fires for an in-process owner; the review
    /// window's owner is a different view tree, hence the notification.)
    static let marvinAgentChangesDidMutate = Notification.Name("marvin.agentChangesDidMutate")
}

// MARK: - Wire models (mirror sidecar /api/changes/*)

struct AgentChangedFile: Codable, Identifiable, Equatable {
    let path: String
    let status: String          // "added" | "modified" | "deleted"
    let additions: Int
    let deletions: Int
    let firstTurnId: String?
    let lastTouchedAt: String?
    var id: String { path }
}

struct AgentChangesList: Codable {
    let files: [AgentChangedFile]
}

struct AgentDiffLine: Codable, Equatable {
    let kind: String            // "context" | "added" | "removed"
    let text: String
}

struct AgentDiffHunk: Codable, Identifiable, Equatable {
    let index: Int
    let header: String
    let lines: [AgentDiffLine]
    var id: Int { index }
}

struct AgentFileDiff: Codable, Equatable {
    let path: String
    let status: String
    let hunks: [AgentDiffHunk]
}

// MARK: - Service

/// HTTP client for /api/changes/*. Mirrors FilesService' shape — same
/// loopback base URL, same x-marvin-client CSRF header on mutations.
@MainActor
final class ChangesService {
    static let shared = ChangesService()
    private let baseURL = ServerConfig.baseURL
    private let session = UserKey.makeSession {
        $0.timeoutIntervalForRequest = 30
        $0.timeoutIntervalForResource = 60
    }

    private init() {}

    func fetchChanges(cwd: String, marvinSessionId: String) async throws -> [AgentChangedFile] {
        var comps = URLComponents(
            url: baseURL.appendingPathComponent("api/changes"),
            resolvingAgainstBaseURL: false
        )!
        comps.queryItems = [
            URLQueryItem(name: "cwd", value: cwd),
            URLQueryItem(name: "marvinSessionId", value: marvinSessionId),
        ]
        let (data, response) = try await session.data(from: comps.url!)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            return []  // listing is best-effort UI sugar; never surface an error row
        }
        return (try? JSONDecoder().decode(AgentChangesList.self, from: data))?.files ?? []
    }

    func fetchDiff(cwd: String, marvinSessionId: String, path: String) async throws -> AgentFileDiff {
        var comps = URLComponents(
            url: baseURL.appendingPathComponent("api/changes/diff"),
            resolvingAgainstBaseURL: false
        )!
        comps.queryItems = [
            URLQueryItem(name: "cwd", value: cwd),
            URLQueryItem(name: "marvinSessionId", value: marvinSessionId),
            URLQueryItem(name: "path", value: path),
        ]
        let (data, response) = try await session.data(from: comps.url!)
        guard let http = response as? HTTPURLResponse, (200..<300).contains(http.statusCode) else {
            throw FilesServiceError.httpStatus(
                (response as? HTTPURLResponse)?.statusCode ?? -1,
                body: String(data: data, encoding: .utf8)
            )
        }
        return try JSONDecoder().decode(AgentFileDiff.self, from: data)
    }

    /// Accept / reject — all files (path nil), one file, or one hunk.
    /// Returns false on a 409 (stale hunk index) so the caller refetches.
    @discardableResult
    func resolve(
        cwd: String,
        marvinSessionId: String,
        action: String,
        path: String? = nil,
        hunkIndex: Int? = nil
    ) async throws -> Bool {
        var req = URLRequest(url: baseURL.appendingPathComponent("api/changes/resolve"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        var body: [String: Any] = [
            "cwd": cwd,
            "marvinSessionId": marvinSessionId,
            "action": action,
        ]
        if let path { body["path"] = path }
        if let hunkIndex { body["hunkIndex"] = hunkIndex }
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (_, response) = try await UserKey.send(req, over: session)
        guard let http = response as? HTTPURLResponse else { return false }
        if http.statusCode == 409 { return false }
        return (200..<300).contains(http.statusCode)
    }
}

// MARK: - Diff view mode

enum DiffViewMode: String, CaseIterable {
    case split   // side-by-side, original | modified — the VS Code default
    case inline  // unified single column
}

// MARK: - Review model

@MainActor
@Observable
final class ReviewChangesModel {
    let cwd: String
    let marvinSessionId: String
    /// Called after every successful mutation so an in-process host can
    /// refresh. The review window also posts `.marvinAgentChangesDidMutate`
    /// so cross-window listeners (the chat strip) stay current.
    var onMutate: (() -> Void)?

    var files: [AgentChangedFile] = []
    var selectedPath: String? = nil
    var diff: AgentFileDiff? = nil {
        didSet { numbered = Self.number(diff) }
    }
    /// `diff`'s hunks with their line numbers, in the same order.
    private(set) var numbered: [[UnifiedDiffLine]] = []
    var busy = false
    var loadError: String? = nil
    var viewMode: DiffViewMode = .split

    init(cwd: String, marvinSessionId: String) {
        self.cwd = cwd
        self.marvinSessionId = marvinSessionId
    }

    func refresh() async {
        files = (try? await ChangesService.shared.fetchChanges(
            cwd: cwd, marvinSessionId: marvinSessionId)) ?? []
        // Keep a valid selection; fall to the first file; clear when done.
        if let sel = selectedPath, files.contains(where: { $0.path == sel }) {
            await loadDiff(for: sel)
        } else if let first = files.first {
            selectedPath = first.path
            await loadDiff(for: first.path)
        } else {
            selectedPath = nil
            diff = nil
        }
    }

    func select(_ path: String) {
        selectedPath = path
        Task { await loadDiff(for: path) }
    }

    private func loadDiff(for path: String) async {
        do {
            diff = try await ChangesService.shared.fetchDiff(
                cwd: cwd, marvinSessionId: marvinSessionId, path: path)
            loadError = nil
            reconcileComments(path: path, hunks: numbered)
        } catch {
            diff = nil
            loadError = ErrorText.plain(error)
        }
    }

    static func number(_ diff: AgentFileDiff?) -> [[UnifiedDiffLine]] {
        (diff?.hunks ?? []).map { hunk in
            UnifiedDiff.number(header: hunk.header, lines: hunk.lines.map { ($0.kind, $0.text) })
        }
    }

    private func reconcileComments(path: String, hunks: [[UnifiedDiffLine]]?) {
        LineCommentStore.shared.update(marvinSessionId) { $0.reconcile(path: path, hunks: hunks) }
    }

    /// Before a send: check every commented file, not only the one on screen.
    func reconcileCommentedFiles() async {
        for path in Set(LineCommentStore.shared.pending(marvinSessionId).map(\.anchor.path)) {
            do {
                let fresh = try await ChangesService.shared.fetchDiff(
                    cwd: cwd, marvinSessionId: marvinSessionId, path: path)
                reconcileComments(path: path, hunks: Self.number(fresh))
            } catch FilesServiceError.httpStatus(404, _) {
                reconcileComments(path: path, hunks: nil)   // no pending change left
            } catch {
                // Unknown is not "changed": leave the flag as it was.
            }
        }
    }

    func resolve(action: String, path: String? = nil, hunkIndex: Int? = nil) {
        guard !busy else { return }
        busy = true
        Task {
            defer { busy = false }
            // A false return = stale hunk index (409) — the refresh below
            // re-syncs the indices, so the user just clicks again.
            _ = try? await ChangesService.shared.resolve(
                cwd: cwd, marvinSessionId: marvinSessionId,
                action: action, path: path, hunkIndex: hunkIndex)
            await refresh()
            onMutate?()
            NotificationCenter.default.post(name: .marvinAgentChangesDidMutate, object: nil)
        }
    }
}

// MARK: - Review window target (app scope)

/// The (cwd, session) the review window should display. ChatPreviewView
/// stamps this from the exact pair it already tracks, then opens the
/// "marvin-review" window — which reads from here. A singleton because the
/// window scene and the chat view live in different view trees and a sheet's
/// captured value isn't available across that boundary.
@MainActor
@Observable
final class ReviewWindowTarget {
    static let shared = ReviewWindowTarget()
    private init() {}
    var cwd: String? = nil
    var sid: String? = nil
    /// Changes whenever the target pair changes — drives the window's
    /// model rebuild so reopening for a different session re-fetches.
    var token: String { "\(cwd ?? "—")|\(sid ?? "—")" }
}

// MARK: - Review window (own large resizable window)

@MainActor struct ReviewChangesWindow: View {
    @Environment(ReviewWindowTarget.self) private var target
    @State private var model: ReviewChangesModel? = nil
    @State private var builtToken: String = ""

    var body: some View {
        Group {
            if let model {
                ReviewChangesScreen(model: model)
                    .id(builtToken)
            } else {
                noSession
            }
        }
        .frame(minWidth: 820, minHeight: 520)
        .onAppear { rebuildIfNeeded() }
        .onChange(of: target.token) { _, _ in rebuildIfNeeded() }
    }

    private func rebuildIfNeeded() {
        guard let cwd = target.cwd, let sid = target.sid else {
            model = nil
            builtToken = ""
            return
        }
        let token = target.token
        if token == builtToken, model != nil { return }
        builtToken = token
        model = ReviewChangesModel(cwd: cwd, marvinSessionId: sid)
    }

    private var noSession: some View {
        PaneEmptyView(state: PaneEmptyState(
            headline: "No session to review",
            hint: "Open the review from the changed-files strip in a chat tab.",
            symbol: "tray"))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
    }
}

// MARK: - Review screen (file list + diff editor)

@MainActor struct ReviewChangesScreen: View {
    @State var model: ReviewChangesModel

    /// Paths the user chose to render despite the large-diff guard (fix 3).
    /// Keyed by path so switching files re-applies the guard.
    @State private var expandedLarge: Set<String> = []

    /// A reject that is waiting on the user's answer (audit K1). Restoring
    /// baselines rewrites files on disk with no undo, so a file or a whole
    /// review asks first; a single hunk does not (`ReviewRejectScope`).
    @State private var pendingReject: ReviewRejectScope?

    /// The comment being written or edited in the composer under the diff.
    @State private var draft: CommentDraft?
    /// The keyboard's line, and the other end of a Shift-extended range.
    @State private var cursor: DiffLinePosition?
    @State private var rangeStart: DiffLinePosition?
    @State private var showingSend = false
    @FocusState private var diffFocused: Bool

    private var store: LineCommentStore { .shared }

    /// Above this many diff lines a file is held behind a "Show anyway"
    /// placeholder (GitHub's "Large diffs are not rendered by default").
    private let largeDiffLineCap = 1500

    var body: some View {
        VStack(spacing: 0) {
            toolbar
            MarvinDivider()
            if model.files.isEmpty {
                emptyState
            } else {
                HSplitView {
                    fileList
                        .frame(minWidth: 240, idealWidth: 280, maxWidth: 380)
                    diffPane
                        .frame(minWidth: 520, maxWidth: .infinity)
                }
            }
        }
        .task(id: model.marvinSessionId) { await model.refresh() }
        // Line positions belong to one diff; the draft keeps its anchor.
        .onChange(of: model.diff) { _, _ in
            cursor = nil
            rangeStart = nil
            draft?.from = nil
        }
        .sheet(isPresented: $showingSend) {
            LineCommentSendSheet(sessionId: model.marvinSessionId, cwd: model.cwd, onClose: { showingSend = false })
                .task {
                    await model.refresh()
                    await model.reconcileCommentedFiles()
                }
        }
        .confirmationDialog(
            pendingReject?.title ?? "",
            isPresented: Binding(get: { pendingReject != nil }, set: { if !$0 { pendingReject = nil } }),
            titleVisibility: .visible,
            presenting: pendingReject
        ) { scope in
            Button(scope.confirmLabel, role: .destructive) { performReject(scope) }
            Button("Cancel", role: .cancel) {}
        } message: { scope in
            Text(scope.message)
        }
    }

    private func requestReject(_ scope: ReviewRejectScope) {
        if scope.needsConfirmation { pendingReject = scope } else { performReject(scope) }
    }

    private func performReject(_ scope: ReviewRejectScope) {
        switch scope {
        case .all: model.resolve(action: "reject")
        case .file(let path): model.resolve(action: "reject", path: path)
        case .hunk: break // hunks go straight through `hunkHeaderBar`
        }
    }

    private var toolbar: some View {
        HStack(spacing: 10) {
            Image(systemName: "checklist")
                .foregroundStyle(MarvinTheme.textMuted)
            Text("Review agent changes")
                .font(MarvinFont.headline)
            if !model.files.isEmpty {
                Text("\(model.files.count) file\(model.files.count == 1 ? "" : "s")")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            Spacer()
            commentStatus
            Picker("", selection: Binding(
                get: { model.viewMode },
                set: { model.viewMode = $0 }
            )) {
                Image(systemName: "rectangle.split.2x1").tag(DiffViewMode.split)
                    .accessibilityLabel("Split")
                Image(systemName: "list.bullet.rectangle").tag(DiffViewMode.inline)
                    .accessibilityLabel("Inline")
            }
            .pickerStyle(.segmented)
            .accessibilityLabel("Diff layout")
            .frame(width: 92)
            .help("Split — side-by-side. Inline — unified single column.")
            MarvinDivider().frame(height: 16)
            // Accept is the bordered-prominent one; Reject (restores baselines,
            // no undo) is plain and sits a step away from it (U17).
            Button("Reject All") { requestReject(.all(files: model.files.count)) }
                .disabled(model.busy || model.files.isEmpty)
                .padding(.trailing, 6)
            ConsentButton("Accept All", for: model.files.map(\.path)) { model.resolve(action: "accept") }
                .buttonStyle(.borderedProminent)
                // Return must not accept everything while the user is on a
                // line or writing a comment.
                .keyboardShortcut(draft == nil && cursor == nil ? .defaultAction : nil)
                .disabled(model.busy || model.files.isEmpty)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }

    /// The count of unsent comments and the way to send them.
    @ViewBuilder
    private var commentStatus: some View {
        let sid = model.marvinSessionId
        let count = store.pending(sid).count
        if store.list(sid).all.contains(where: { store.sending.contains($0.id) }) {
            Text("Sending comments\u{2026}")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
        }
        if count > 0, store.failed.contains(sid) {
            Label("Not sent, comments kept", systemImage: "exclamationmark.triangle")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.warning)
        }
        if count > 0 {
            Button(sendCommentsLabel(count)) { showingSend = true }
                .keyboardShortcut(.return, modifiers: [.command, .shift])
                .help("Review the message and send it to this tab's chat (\u{21E7}\u{2318}\u{21A9}).")
            MarvinDivider().frame(height: 16)
        }
    }

    private var emptyState: some View {
        filling(PaneEmptyView(state: PaneEmptyState(
            headline: "No pending agent changes",
            hint: "Edits made in this tab appear here to accept or reject.",
            symbol: "checkmark.seal")))
    }

    private func filling(_ view: some View) -> some View {
        view.frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private var fileList: some View {
        List(model.files, selection: Binding(
            get: { model.selectedPath },
            set: { if let p = $0 { model.select(p) } }
        )) { file in
            HStack(spacing: 6) {
                statusGlyph(file.status)
                VStack(alignment: .leading, spacing: 1) {
                    Text((file.path as NSString).lastPathComponent)
                        .font(MarvinFont.code)
                        .foregroundStyle(.primary)
                        .lineLimit(1)
                    Text((file.path as NSString).deletingLastPathComponent)
                        .font(MarvinFont.detail)
                        .foregroundStyle(.secondary) // ui-standard:allow native List selection recolours it
                        .lineLimit(1)
                        .truncationMode(.head)
                }
                Spacer(minLength: 4)
                Text("+\(file.additions)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(GitDecorationColor.added)
                Text("−\(file.deletions)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(GitDecorationColor.deleted)
            }
            .tag(file.path)
            .contextMenu {
                Button("Accept File") { model.resolve(action: "accept", path: file.path) }
                Button("Reject File") { requestReject(.file(path: file.path)) }
            }
        }
        .listStyle(.sidebar)
    }

    private var diffPane: some View {
        VStack(spacing: 0) {
            if let diff = model.diff {
                HStack(spacing: 8) {
                    statusGlyph(diff.status)
                    Text(diff.path)
                        .font(MarvinFont.code)
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer()
                    Button("Comment") { commentAtCursor() }
                        .controlSize(.small)
                        .keyboardShortcut("m", modifiers: [.command, .shift])
                        .help("Comment on the selected line (\u{21E7}\u{2318}M). In the diff: arrows move, Shift-arrows extend, Return or C comments.")
                        .accessibilityLabel("Comment on the selected line")
                        .padding(.trailing, 6)
                    Button("Reject File") { requestReject(.file(path: diff.path)) }
                        .controlSize(.small)
                        .disabled(model.busy)
                        .padding(.trailing, 6)
                    ConsentButton("Accept File", for: diff.path) { model.resolve(action: "accept", path: diff.path) }
                        .buttonStyle(.borderedProminent)
                        .controlSize(.small)
                        .disabled(model.busy)
                }
                .padding(.horizontal, 12)
                .padding(.vertical, 8)
                // Opaque + raised so the scrolling diff (line numbers) can
                // never ride up over the file name / path / actions. The
                // ScrollView below is .clipped() and given a lower zIndex.
                .background(Color(nsColor: .windowBackgroundColor))
                .zIndex(1)
                MarvinDivider()
                    .zIndex(1)
                // Fix 1 — an added/deleted file has no counterpart side, so it
                // renders single-column (like GitHub) regardless of the toggle;
                // a banner says why. The Original/Modified header only makes
                // sense for a real two-column (modified-file split) view.
                let unified = isUnified(diff)
                if diff.status == "added" || diff.status == "deleted" {
                    addedDeletedBanner(diff.status).zIndex(1)
                    MarvinDivider().zIndex(1)
                } else if model.viewMode == .split {
                    columnHeader.zIndex(1)
                    MarvinDivider().zIndex(1)
                }
                // Fix 3 — hold a very large diff behind a "Show anyway" gate so
                // a huge generated file can't lock the window on open.
                let lineCount = diff.hunks.reduce(0) { $0 + $1.lines.count }
                if lineCount > largeDiffLineCap && !expandedLarge.contains(diff.path) {
                    largeDiffPlaceholder(path: diff.path, lines: lineCount).zIndex(0)
                } else {
                    // Fix 2 — one flat LazyVStack over EVERY row (hunk headers
                    // interleaved) so the rows virtualise even when the file is
                    // a single all-added hunk; the old per-hunk VStack realised
                    // every row up front and hung the window on a new file.
                    let marks = marks(for: diff)
                    ScrollViewReader { proxy in
                        ScrollView([.vertical, .horizontal]) {
                            LazyVStack(alignment: .leading, spacing: 0) {
                                ForEach(rowItems(for: diff, unified: unified, marks: marks)) { item in
                                    rowView(item, marks: marks)
                                }
                            }
                            .padding(12)
                            .frame(minWidth: unified ? 480 : 760, alignment: .leading)
                        }
                        .focusable()
                        .focused($diffFocused)
                        .focusEffectDisabled()
                        // The system ring is off. Until a line is selected (and
                        // highlighted), this says the arrow keys are here.
                        .overlay {
                            if diffFocused && cursor == nil {
                                Rectangle()
                                    .strokeBorder(Color.accentColor.opacity(0.8), lineWidth: 1.5)
                                    .allowsHitTesting(false)
                            }
                        }
                        .onKeyPress(keys: [.upArrow, .downArrow], phases: [.down, .repeat]) { press in
                            moveCursor(press.key == .upArrow ? -1 : 1, extend: press.modifiers.contains(.shift))
                            if let id = cursorRowId(diff, unified: unified) { proxy.scrollTo(id) }
                            return .handled
                        }
                        .onKeyPress(keys: [.return, "c"]) { _ in
                            commentAtCursor()
                            return .handled
                        }
                        .onKeyPress(.escape) {
                            guard cursor != nil, draft == nil else { return .ignored }
                            cursor = nil
                            rangeStart = nil
                            return .handled
                        }
                        // A click in the diff gives it the arrow keys.
                        .simultaneousGesture(TapGesture().onEnded { diffFocused = true })
                        .accessibilityLabel("Diff of \(diff.path)")
                    }
                    .zIndex(0)
                    .clipped()
                }
            } else if let err = model.loadError {
                filling(PaneEmptyView(
                    state: .couldNotLoad("this diff", reason: err),
                    actionTitle: "Retry",
                    action: { if let path = model.selectedPath { model.select(path) } }))
            } else {
                filling(PaneEmptyView(state: PaneEmptyState(headline: "Select a file", symbol: "doc.text")))
            }
            if let draft {
                MarvinDivider()
                LineCommentComposer(
                    title: "\((draft.anchor.path as NSString).lastPathComponent), \(draft.anchor.lineLabel)",
                    initialText: draft.initialText,
                    isEdit: draft.editing != nil,
                    onSave: saveDraft,
                    onCancel: closeDraft
                )
                // Another comment to edit is another field; moving or
                // extending a new one keeps what was typed.
                .id(draft.editing)
            }
        }
    }

    /// "Original / Modified" captions over the two diff columns.
    private var columnHeader: some View {
        HStack(spacing: 0) {
            Text("Original")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, 12)
            Text("Modified")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, 12)
        }
        .padding(.vertical, 4)
        .background(MarvinTheme.background)
    }

    // MARK: Flattened row model (fix 2 — virtualisable)

    /// A single renderable line of the diff: a hunk header, an inline line, or
    /// a side-by-side row. Flattening every hunk into one list of these lets a
    /// single `LazyVStack` virtualise the whole file — including a new file
    /// that arrives as one all-added hunk (the case that hung the window).
    private struct DiffRowItem: Identifiable {
        let id: String
        let content: Content
        enum Content {
            case header(AgentDiffHunk, path: String)
            case inline(AgentDiffLine, DiffLinePosition)
            case split(SBRow, hunk: Int)
            case comment(LineComment, lineChanged: Bool)
        }
    }

    /// Unified single column when the toggle says inline, OR when the file is
    /// added/deleted (no counterpart side to show — fix 1).
    private func isUnified(_ diff: AgentFileDiff) -> Bool {
        model.viewMode == .inline || diff.status == "added" || diff.status == "deleted"
    }

    private func rowItems(for diff: AgentFileDiff, unified: Bool, marks: CommentMarks) -> [DiffRowItem] {
        var items: [DiffRowItem] = []
        func cards(at positions: [DiffLinePosition]) {
            for comment in positions.flatMap({ marks.cards[$0] ?? [] }) {
                items.append(.init(id: "c\(comment.id)", content: .comment(comment, lineChanged: false)))
            }
        }
        for comment in marks.changed {
            items.append(.init(id: "c\(comment.id)", content: .comment(comment, lineChanged: true)))
        }
        for (h, hunk) in diff.hunks.enumerated() {
            items.append(.init(id: "h\(hunk.index)", content: .header(hunk, path: diff.path)))
            if unified {
                for (i, line) in hunk.lines.enumerated() {
                    let position = DiffLinePosition(hunk: h, line: i)
                    items.append(.init(id: "h\(hunk.index)-l\(i)", content: .inline(line, position)))
                    cards(at: [position])
                }
            } else {
                for row in sideBySideRows(hunk) {
                    items.append(.init(id: "h\(hunk.index)-s\(row.id)", content: .split(row, hunk: h)))
                    // A context row is one line in both columns.
                    let lines = [row.leftIndex, row.kind == .context ? nil : row.rightIndex].compactMap { $0 }
                    cards(at: lines.map { DiffLinePosition(hunk: h, line: $0) })
                }
            }
        }
        return items
    }

    @ViewBuilder
    private func rowView(_ item: DiffRowItem, marks: CommentMarks) -> some View {
        switch item.content {
        case let .header(hunk, path): hunkHeaderBar(hunk, path: path)
        case let .inline(line, position):
            let kind = Self.unifiedKind(line.kind)
            CommentableCell(
                info: cellComment(at: position, sides: [.old, .new], marks: marks),
                wash: DiffStyle.wash(kind),
                content: diffLineRow(line))
        case let .split(row, hunk): splitRowView(row, hunk: hunk, marks: marks)
        case let .comment(comment, lineChanged):
            LineCommentCard(
                comment: comment,
                state: marks.sending.contains(comment.id) ? .sending : comment.sentAt == nil ? .pending : .sent,
                lineChanged: lineChanged,
                onEdit: {
                    draft = CommentDraft(anchor: comment.anchor, from: nil, editing: comment.id, initialText: comment.text)
                },
                onDelete: {
                    if draft?.editing == comment.id { closeDraft() }
                    store.update(model.marvinSessionId) { $0.delete(comment.id) }
                })
        }
    }

    private func splitRowView(_ row: SBRow, hunk: Int, marks: CommentMarks) -> some View {
        HStack(alignment: .top, spacing: 0) {
            CommentableCell(
                info: row.leftIndex.flatMap {
                    cellComment(at: DiffLinePosition(hunk: hunk, line: $0), sides: [.old], marks: marks)
                },
                wash: leftTint(row.kind),
                content: sbCell(num: row.leftNum, text: row.leftText, tint: leftTint(row.kind), sign: leftSign(row.kind)))
            MarvinDivider()
            CommentableCell(
                info: row.rightIndex.flatMap {
                    cellComment(at: DiffLinePosition(hunk: hunk, line: $0), sides: [.new], marks: marks)
                },
                wash: rightTint(row.kind),
                content: sbCell(num: row.rightNum, text: row.rightText, tint: rightTint(row.kind), sign: rightSign(row.kind)))
        }
    }

    // MARK: Line comments

    private struct CommentDraft {
        var anchor: LineCommentAnchor
        /// The line the range started on; nil once the diff it was in is gone.
        var from: DiffLinePosition?
        let editing: UUID?
        let initialText: String
    }

    /// Where this file's comments sit in the diff on screen.
    private struct CommentMarks {
        /// Cards, keyed by the last line of each comment.
        var cards: [DiffLinePosition: [LineComment]] = [:]
        /// Comments whose lines are no longer here as they were.
        var changed: [LineComment] = []
        /// Commented lines per side; true when an unsent comment is there.
        var covered: [LineCommentSide: [DiffLinePosition: Bool]] = [.old: [:], .new: [:]]
        /// The range being commented, or the keyboard selection.
        var selected: Set<DiffLinePosition> = []
        var selectedSide: LineCommentSide?
        var sending: Set<UUID> = []
    }

    private func marks(for diff: AgentFileDiff) -> CommentMarks {
        var marks = CommentMarks()
        marks.sending = store.sending
        for comment in store.list(model.marvinSessionId).all where comment.anchor.path == diff.path {
            guard let positions = comment.anchor.positions(in: model.numbered), let last = positions.last else {
                // A sent comment on a line that moved on has nothing left to say here.
                if comment.sentAt == nil { marks.changed.append(comment) }
                continue
            }
            marks.cards[last, default: []].append(comment)
            for position in positions {
                let unsent = comment.sentAt == nil || marks.covered[comment.anchor.side]?[position] == true
                marks.covered[comment.anchor.side, default: [:]][position] = unsent
            }
        }
        if let draft, draft.anchor.path == diff.path {
            marks.selected = Set(draft.anchor.positions(in: model.numbered) ?? [])
            marks.selectedSide = draft.anchor.side
        } else if let cursor {
            let range = anchor(from: rangeStart ?? cursor, to: cursor)
            marks.selected = Set(range?.positions(in: model.numbered) ?? [])
            marks.selected.insert(cursor)
            // One line under the cursor lights both columns of a context row.
            marks.selectedSide = rangeStart == nil ? nil : range?.side
        }
        return marks
    }

    private func cellComment(
        at position: DiffLinePosition, sides: [LineCommentSide], marks: CommentMarks
    ) -> CellComment? {
        // Read off the line itself: building an anchor walks the whole hunk,
        // too much for every cell of a one-hunk new file.
        guard model.numbered.indices.contains(position.hunk),
              model.numbered[position.hunk].indices.contains(position.line) else { return nil }
        let line = model.numbered[position.hunk][position.line]
        let location = line.newNumber.map { "line \($0) (new side)" } ?? "line \(line.oldNumber ?? 0) (old side)"
        let found = sides.compactMap { marks.covered[$0]?[position] }
        let endsHere = (marks.cards[position] ?? []).filter { sides.contains($0.anchor.side) }
        return CellComment(
            location: location,
            pending: endsHere.isEmpty ? nil : endsHere.contains { $0.sentAt == nil },
            selected: marks.selected.contains(position) && marks.selectedSide.map(sides.contains) != false,
            commented: !found.isEmpty,
            comment: { extend in startComment(at: position, extend: extend) })
    }

    private func anchor(from: DiffLinePosition, to: DiffLinePosition) -> LineCommentAnchor? {
        guard let path = model.diff?.path else { return nil }
        return LineCommentAnchor.make(path: path, hunks: model.numbered, from: from, to: to)
    }

    private func startComment(at position: DiffLinePosition, extend: Bool) {
        if extend, let current = draft, current.editing == nil, let from = current.from,
           let range = anchor(from: from, to: position) {
            draft?.anchor = range
        } else if let line = anchor(from: position, to: position) {
            draft = CommentDraft(anchor: line, from: position, editing: nil, initialText: "")
        }
        cursor = position
        rangeStart = nil
    }

    private var linePositions: [DiffLinePosition] {
        model.numbered.enumerated().flatMap { h, lines in
            lines.indices.map { DiffLinePosition(hunk: h, line: $0) }
        }
    }

    private var firstChangedLine: DiffLinePosition? {
        linePositions.first { model.numbered[$0.hunk][$0.line].kind != .context } ?? linePositions.first
    }

    private func moveCursor(_ step: Int, extend: Bool) {
        let all = linePositions
        guard let current = cursor, let i = all.firstIndex(of: current) else {
            cursor = firstChangedLine
            return
        }
        rangeStart = extend ? (rangeStart ?? current) : nil
        cursor = all[min(max(i + step, 0), all.count - 1)]
    }

    private func cursorRowId(_ diff: AgentFileDiff, unified: Bool) -> String? {
        guard let cursor, diff.hunks.indices.contains(cursor.hunk) else { return nil }
        let hunk = diff.hunks[cursor.hunk]
        if unified { return "h\(hunk.index)-l\(cursor.line)" }
        return sideBySideRows(hunk)
            .first { $0.leftIndex == cursor.line || $0.rightIndex == cursor.line }
            .map { "h\(hunk.index)-s\($0.id)" }
    }

    private func commentAtCursor() {
        guard let target = cursor ?? firstChangedLine,
              let range = anchor(from: rangeStart ?? target, to: target) ?? anchor(from: target, to: target)
        else { return }
        draft = CommentDraft(anchor: range, from: rangeStart ?? target, editing: nil, initialText: "")
        cursor = target
        rangeStart = nil
    }

    private func saveDraft(_ text: String) {
        guard let draft else { return }
        store.update(model.marvinSessionId) { list in
            if let id = draft.editing {
                list.edit(id, text: text)
            } else {
                list.add(draft.anchor, text: text)
            }
        }
        closeDraft()
    }

    private func closeDraft() {
        draft = nil
        diffFocused = true
    }

    /// Banner for an added/deleted file shown above its single-column diff.
    private func addedDeletedBanner(_ status: String) -> some View {
        let added = status == "added"
        return HStack(spacing: 6) {
            Image(systemName: added ? "plus.circle" : "minus.circle")
                .foregroundStyle(added ? MarvinTheme.success : MarvinTheme.danger)
            Text(added
                 ? "New file — showing the full added contents (no original to compare)."
                 : "Deleted file — showing the removed contents (no modified version).")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
            Spacer()
        }
        .font(MarvinFont.detail)
        .padding(.horizontal, 12)
        .padding(.vertical, 5)
        .background(MarvinTheme.background)
    }

    /// Fix 3 — a large diff is held behind a click so it can't hang the window.
    private func largeDiffPlaceholder(path: String, lines: Int) -> some View {
        filling(PaneEmptyView(
            state: PaneEmptyState(
                headline: "Large diff: \(lines) lines",
                hint: "Not shown by default, to keep the window responsive.",
                symbol: "doc.text.magnifyingglass"),
            actionTitle: "Show Anyway",
            action: { expandedLarge.insert(path) }))
    }

    private func sbCell(num: Int?, text: String?, tint: Color, sign: String) -> some View {
        HStack(alignment: .top, spacing: 0) {
            Text(num.map(String.init) ?? "")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(width: 40, alignment: .trailing)
                .padding(.trailing, 4)
            // Added and removed were a 10% green or red wash and nothing else
            // (K6). The sign says it without colour, as the unified view does.
            Text(sign)
                .font(DiffStyle.font)
                .foregroundStyle(sign == "+" ? DiffStyle.signColor(.added) : sign == "−" ? DiffStyle.signColor(.removed) : MarvinTheme.textMuted)
                .frame(width: 10, alignment: .center)
                .padding(.trailing, 2)
                .accessibilityHidden(true)
            Text(text ?? " ")
                .font(DiffStyle.font)
                .foregroundStyle(.primary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.vertical, 1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(Self.cellDescription(sign: sign, text: text))
    }

    private static func cellDescription(sign: String, text: String?) -> String {
        let body = (text ?? "").isEmpty ? "blank line" : text!
        switch sign {
        case "+": return "added: \(body)"
        case "−": return "removed: \(body)"
        default: return body
        }
    }

    private func leftSign(_ kind: SBRowKind) -> String {
        switch kind {
        case .removed, .modified: return "−"
        case .added, .context: return " "
        }
    }

    private func rightSign(_ kind: SBRowKind) -> String {
        switch kind {
        case .added, .modified: return "+"
        case .removed, .context: return " "
        }
    }

    private func leftTint(_ kind: SBRowKind) -> Color {
        switch kind {
        case .removed, .modified: return DiffStyle.removedWash
        case .added: return DiffStyle.gapWash  // empty gutter on the original side
        case .context: return .clear
        }
    }

    private func rightTint(_ kind: SBRowKind) -> Color {
        switch kind {
        case .added, .modified: return DiffStyle.addedWash
        case .removed: return DiffStyle.gapWash  // empty gutter on the modified side
        case .context: return .clear
        }
    }

    // MARK: Inline (unified) rendering

    private func diffLineRow(_ line: AgentDiffLine) -> some View {
        DiffLineRow(kind: Self.unifiedKind(line.kind), text: line.text)
    }

    private static func unifiedKind(_ kind: String) -> UnifiedDiffLine.Kind {
        switch kind {
        case "added": return .added
        case "removed": return .removed
        default: return .context
        }
    }

    // MARK: Shared hunk header (accept/reject buttons)

    private func hunkHeaderBar(_ hunk: AgentDiffHunk, path: String) -> some View {
        DiffHunkBar(header: hunk.header) {
            // Rejecting restores the baseline on disk; accepting only stops the
            // hunk counting as pending. Same size, different weight: Reject is
            // plain text, Accept is the bordered control (U17). The file and
            // review-wide buttons step up one more rung.
            ConsentButton(for: [path, hunk.header]) {
                model.resolve(action: "reject", path: path, hunkIndex: hunk.index)
            } label: {
                Label("Reject", systemImage: "xmark")
                    .font(MarvinFont.detail)
            }
            .buttonStyle(.borderless)
            .foregroundStyle(MarvinTheme.textMuted)
            .disabled(model.busy)
            .help("Revert this hunk on disk; the rest of the file stays.")
            ConsentButton(for: [path, hunk.header]) {
                model.resolve(action: "accept", path: path, hunkIndex: hunk.index)
            } label: {
                Label("Accept", systemImage: "checkmark")
                    .font(MarvinFont.detail)
            }
            .controlSize(.small)
            .disabled(model.busy)
            .help("Keep this hunk; it stops counting as a pending change.")
        }
    }

    private func statusGlyph(_ status: String) -> some View {
        let (symbol, colour): (String, Color) = switch status {
        case "added": ("plus.circle.fill", MarvinTheme.success)
        case "deleted": ("minus.circle.fill", MarvinTheme.danger)
        default: ("pencil.circle.fill", MarvinTheme.warning)
        }
        return Image(systemName: symbol)
            .font(.system(size: 11))
            .foregroundStyle(colour)
    }
}

// MARK: - Side-by-side row construction

enum SBRowKind { case context, modified, added, removed }

struct SBRow: Identifiable {
    let id: Int
    let leftNum: Int?
    let leftText: String?
    let rightNum: Int?
    let rightText: String?
    let kind: SBRowKind
    /// The line's index in the hunk, per column.
    let leftIndex: Int?
    let rightIndex: Int?
}

/// Pull the original/modified starting line numbers out of a unified hunk
/// header: `@@ -<old>,<n> +<new>,<m> @@ …`. Defaults to 1/1 if malformed.
private func parseHunkStarts(_ header: String) -> (old: Int, new: Int) {
    var old = 1, new = 1
    for token in header.split(separator: " ") {
        if token.hasPrefix("-") {
            if let n = token.dropFirst().split(separator: ",").first.flatMap({ Int($0) }) { old = n }
        } else if token.hasPrefix("+") {
            if let n = token.dropFirst().split(separator: ",").first.flatMap({ Int($0) }) { new = n }
        }
    }
    return (old, new)
}

/// Convert a unified hunk into aligned side-by-side rows. A run of removed
/// lines followed by added lines is paired up index-by-index (the common
/// "N lines changed to M lines" shape); leftover removed lines render as
/// left-only (delete), leftover added as right-only (insert). Context lines
/// flush any pending pair and then advance both columns together.
func sideBySideRows(_ hunk: AgentDiffHunk) -> [SBRow] {
    var rows: [SBRow] = []
    var (oldLine, newLine) = parseHunkStarts(hunk.header)
    var rem: [(index: Int, text: String)] = []
    var add: [(index: Int, text: String)] = []
    var idx = 0

    func flush() {
        let n = max(rem.count, add.count)
        var i = 0
        while i < n {
            let l = i < rem.count ? rem[i] : nil
            let r = i < add.count ? add[i] : nil
            let kind: SBRowKind = (l != nil && r != nil) ? .modified : (l != nil ? .removed : .added)
            rows.append(SBRow(
                id: idx,
                leftNum: l != nil ? oldLine : nil,
                leftText: l?.text,
                rightNum: r != nil ? newLine : nil,
                rightText: r?.text,
                kind: kind,
                leftIndex: l?.index,
                rightIndex: r?.index))
            if l != nil { oldLine += 1 }
            if r != nil { newLine += 1 }
            idx += 1
            i += 1
        }
        rem.removeAll(keepingCapacity: true)
        add.removeAll(keepingCapacity: true)
    }

    for (i, line) in hunk.lines.enumerated() {
        switch line.kind {
        case "removed": rem.append((i, line.text))
        case "added": add.append((i, line.text))
        default:
            flush()
            rows.append(SBRow(
                id: idx,
                leftNum: oldLine, leftText: line.text,
                rightNum: newLine, rightText: line.text,
                kind: .context,
                leftIndex: i, rightIndex: i))
            oldLine += 1
            newLine += 1
            idx += 1
        }
    }
    flush()
    return rows
}

// MARK: - Live chip strip (hosted by ChatPreviewView)

@MainActor struct AgentChangesStrip: View {
    let files: [AgentChangedFile]
    var unsentComments = 0
    let onReview: () -> Void

    private var additions: Int { files.reduce(0) { $0 + $1.additions } }
    private var deletions: Int { files.reduce(0) { $0 + $1.deletions } }

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "pencil.and.outline")
                .font(.system(size: 10))
                .foregroundStyle(MarvinTheme.warning)
            if !files.isEmpty {
                Text("\(files.count) file\(files.count == 1 ? "" : "s") changed")
                    .font(MarvinFont.codeSmall)
                Text("+\(additions)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.success)
                Text("−\(deletions)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.danger)
            }
            if unsentComments > 0 {
                Text("\(unsentComments) unsent comment\(unsentComments == 1 ? "" : "s")")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            Spacer()
            Button("Review", action: onReview)
                .font(MarvinFont.detail)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 6)
        .background(MarvinTheme.warning.opacity(0.06))
    }
}
