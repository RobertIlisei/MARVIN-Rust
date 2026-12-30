// ReviewComments — line comments in the Review Changes window: the per-tab
// store, the gutter button, the card under a commented line, the composer and
// the send sheet. The rules (anchoring, "line changed", the message text) are
// `MARVINLogic/LineComments.swift`.
//
// Everything drawn inside the lazy diff takes value snapshots and closures; no
// row holds the store or writes state while it is being laid out (ADR-0062).

import MARVINLogic
import SwiftUI

// MARK: - Store

/// The comments of every tab, persisted per session in UserDefaults
/// (`marvin.lineComments.<sessionId>`).
@MainActor
@Observable
final class LineCommentStore {
    static let shared = LineCommentStore()
    private init() {}

    /// Read by every getter, bumped by every change: the cache itself is not
    /// observed, so filling it while a view body reads is not a mutation.
    private var revision = 0
    @ObservationIgnored private var cache: [String: LineCommentList] = [:]
    /// Comments on their way to the chat: not pending, not yet sent.
    private(set) var sending: Set<UUID> = []
    /// Tabs whose last send did not reach the sidecar.
    private(set) var failed: Set<String> = []

    func list(_ sessionId: String) -> LineCommentList {
        _ = revision
        if let cached = cache[sessionId] { return cached }
        let loaded = LineCommentPersistence.load(sessionId: sessionId, from: .standard)
        cache[sessionId] = loaded
        return loaded
    }

    /// What "Send" would send now.
    func pending(_ sessionId: String) -> [LineComment] {
        list(sessionId).pending.filter { !sending.contains($0.id) }
    }

    func update(_ sessionId: String, _ change: (inout LineCommentList) -> Void) {
        let before = list(sessionId)
        var after = before
        change(&after)
        guard after != before else { return }
        cache[sessionId] = after
        LineCommentPersistence.save(after, sessionId: sessionId, to: .standard)
        revision += 1
    }

    /// Send `text` — the message the user was shown for `ids` — to the tab's
    /// chat as their own message. False when the chat is not on that tab.
    func send(_ text: String, ids: Set<UUID>, sessionId: String, cwd: String) -> Bool {
        guard !ids.isEmpty, sending.isDisjoint(with: ids) else { return false }
        sending.formUnion(ids)
        failed.remove(sessionId)
        let started = ChatPreviewModel.shared.sendComposed(text, sessionId: sessionId, cwd: cwd) { [self] delivered in
            sending.subtract(ids)
            if delivered {
                update(sessionId) { $0.markSent(ids, at: Date()) }
            } else {
                failed.insert(sessionId)
            }
        }
        if !started { sending.subtract(ids) }
        return started
    }

    /// Surface snapshots only: comments that are never written to disk.
    func seed(_ list: LineCommentList?, sessionId: String) {
        cache[sessionId] = list
        revision += 1
    }
}

// MARK: - Gutter

/// What the gutter of one diff cell needs to know.
struct CellComment {
    /// "line 12 (new side)"
    let location: String
    /// nil: no comment. false: only sent ones.
    let pending: Bool?
    /// The keyboard cursor, the range being commented, or a commented line.
    let selected: Bool
    let commented: Bool
    /// `true` when Shift was held: extend the range to this line.
    let comment: (Bool) -> Void
}

/// A diff line with the comment button in front of it. The button shows on
/// hover, on the selected line and on a commented line.
struct CommentableCell<Content: View>: View {
    static var gutterWidth: CGFloat { 18 }

    let info: CellComment?
    /// The cell's own wash, carried under the gutter too.
    let wash: Color
    let content: Content

    @State private var hovering = false

    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            if let info {
                button(info)
                content
                    .accessibilityAction(named: "Comment on \(info.location)") { info.comment(false) }
            } else {
                Color.clear.frame(width: Self.gutterWidth, height: 1)
                content
            }
        }
        .background(wash)
        .overlay {
            if let info, info.selected || info.commented {
                Color.accentColor.opacity(info.selected ? 0.18 : 0.07).allowsHitTesting(false)
            }
        }
        .onHover { hovering = $0 }
    }

    private func button(_ info: CellComment) -> some View {
        Button {
            info.comment(NSEvent.modifierFlags.contains(.shift))
        } label: {
            Image(systemName: info.pending == nil ? "plus.bubble" : "text.bubble.fill")
                .font(.system(size: 10))
                .foregroundStyle(info.pending == false ? MarvinTheme.textMuted : Color.accentColor)
                .frame(width: Self.gutterWidth, height: 16)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(hovering || info.selected || info.pending != nil ? 1 : 0)
        .help("Comment on \(info.location). Shift-click another line to cover a range.")
        .accessibilityLabel(info.pending == nil ? "Comment on \(info.location)" : "Add another comment on \(info.location)")
    }
}

// MARK: - Card

enum LineCommentState {
    case pending, sending, sent
}

/// A comment under its line, or above the file when the line changed.
struct LineCommentCard: View {
    let comment: LineComment
    let state: LineCommentState
    /// Its lines are not in this diff any more: show what it was written on.
    let lineChanged: Bool
    let onEdit: () -> Void
    let onDelete: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 8) {
                Text(comment.anchor.lineLabel.capitalizedFirst)
                    .font(MarvinFont.detail.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                if lineChanged { LineChangedBadge() }
                if state != .pending {
                    Text(state == .sent ? "Sent" : "Sending\u{2026}")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
                Spacer(minLength: 8)
                if state == .pending {
                    Button(action: onEdit) { cardAction("Edit") }
                        .accessibilityLabel("Edit comment on \(comment.anchor.lineLabel)")
                }
                if state != .sending {
                    Button(action: onDelete) { cardAction("Delete") }
                        .accessibilityLabel("Delete comment on \(comment.anchor.lineLabel)")
                }
            }
            .buttonStyle(.borderless)
            .font(MarvinFont.detail)
            if lineChanged {
                Text(comment.anchor.quote.prefix(3).joined(separator: "\n"))
                    .font(DiffStyle.font)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(3)
                    .truncationMode(.tail)
            }
            Text(comment.text)
                .font(MarvinFont.label)
                .foregroundStyle(state == .sent ? MarvinTheme.textMuted : MarvinTheme.textPrimary)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(8)
        // A fixed width: inside a two-axis ScrollView an unbounded card would
        // take its text's one-line width.
        .frame(width: 460, alignment: .leading)
        .background(MarvinTheme.panel, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
        .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).strokeBorder(MarvinTheme.border))
        .padding(.leading, CommentableCell<EmptyView>.gutterWidth)
        .padding(.vertical, 4)
    }

    private func cardAction(_ title: String) -> some View {
        Text(title)
            .padding(.horizontal, MarvinSpace.xs)
            .frame(minHeight: MarvinIcon.hitMinimum)
            .contentShape(Rectangle())
    }
}

struct LineChangedBadge: View {
    var body: some View {
        Label("Line changed", systemImage: "exclamationmark.triangle")
            .font(MarvinFont.detail.weight(.medium))
            .foregroundStyle(MarvinTheme.warning)
    }
}

private extension String {
    var capitalizedFirst: String { prefix(1).uppercased() + dropFirst() }
}

// MARK: - Composer

/// The field under the diff. It owns its text, so typing re-renders this view
/// and not the diff.
struct LineCommentComposer: View {
    /// "UsageLedger.swift, lines 5-7 (new side)"
    let title: String
    let initialText: String
    let isEdit: Bool
    let onSave: (String) -> Void
    let onCancel: () -> Void

    @State private var text = ""
    @FocusState private var focused: Bool

    private var isEmpty: Bool { text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Text("Comment on \(title)")
                    .font(MarvinFont.detail.weight(.semibold))
                    .lineLimit(1)
                    .truncationMode(.middle)
                Spacer(minLength: 8)
                Button("Cancel", action: onCancel)
                    .keyboardShortcut(.cancelAction)
                    .help("Close without saving (esc)")
                    .controlSize(.small)
                Button(isEdit ? "Save" : "Add Comment") { onSave(text) }
                    .keyboardShortcut(.return, modifiers: .command)
                    .help("Save the comment (\u{2318}\u{21A9})")
                    .buttonStyle(.borderedProminent)
                    .controlSize(.small)
                    .disabled(isEmpty)
            }
            TextEditor(text: $text)
                .font(MarvinFont.label)
                .hidesIdleScroller()
                .focused($focused)
                .scrollContentBackground(.hidden)
                .padding(4)
                .frame(height: 64)
                .background(MarvinTheme.panel, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
                .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).strokeBorder(MarvinTheme.border))
                .accessibilityLabel("Comment text")
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(MarvinTheme.background)
        .onAppear {
            text = initialText
            focused = true
        }
    }
}

// MARK: - Send sheet

/// Every unsent comment, a covering sentence, and the exact message.
struct LineCommentSendSheet: View {
    let sessionId: String
    let cwd: String
    let onClose: () -> Void

    @State private var cover = ""

    var body: some View {
        let store = LineCommentStore.shared
        let chat = ChatPreviewModel.shared
        let comments = store.pending(sessionId)
        let message = comments.isEmpty ? "" : LineCommentMessage.format(comments, cover: cover)
        let onThisTab = chat.loadedSessionId == sessionId && !chat.isHydrating
        let sameProject = MarvinBridge.shared.projectWorkDir == cwd

        return VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Send comments to the chat",
                message: "They go to this tab's chat as a message from you."
            )
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(comments) { comment in
                        row(comment)
                        MarvinDivider()
                    }
                }
            }
            .frame(height: 140)
            TextField("Covering sentence (optional)", text: $cover)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("Covering sentence")
            Text("This is what will be sent")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                Text(message)
                    .font(DiffStyle.font)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .topLeading)
                    .padding(8)
            }
            .frame(minHeight: 180)
            .background(MarvinTheme.panel, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).strokeBorder(MarvinTheme.border))
            MarvinSheetFooter {
                if !sameProject {
                    notice("These comments belong to another project. Open it to send them.")
                } else if !onThisTab {
                    notice(chat.isHydrating ? "Loading the tab\u{2026}" : "The chat is showing another tab.")
                    Button("Show This Tab") {
                        chat.selectSession(sessionId, fallbackProjectId: MarvinBridge.shared.activeProjectId)
                    }
                    .controlSize(.small)
                    .disabled(chat.isHydrating)
                } else if chat.isSending {
                    notice("A turn is running; this message joins it, like a typed one.")
                }
            } actions: {
                Button("Cancel", action: onClose)
                    .keyboardShortcut(.cancelAction)
                Button(sendCommentsLabel(comments.count)) {
                    if store.send(message, ids: Set(comments.map(\.id)), sessionId: sessionId, cwd: cwd) { onClose() }
                }
                .keyboardShortcut(.defaultAction)
                .buttonStyle(.borderedProminent)
                .disabled(comments.isEmpty || !onThisTab || !sameProject)
            }
        }
        .padding(MarvinSpace.sheet)
        .frame(width: 640, height: 560)
    }

    private func notice(_ text: String) -> some View {
        Text(text)
            .font(MarvinFont.detail)
            .foregroundStyle(MarvinTheme.textMuted)
    }

    private func row(_ comment: LineComment) -> some View {
        HStack(alignment: .top, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 8) {
                    Text("\(comment.anchor.path):\(comment.anchor.lineRange) (\(comment.anchor.side.rawValue))")
                        .font(MarvinFont.codeSmall)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                        .truncationMode(.head)
                    if comment.lineChanged { LineChangedBadge() }
                }
                Text(comment.text)
                    .font(MarvinFont.label)
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            Button {
                LineCommentStore.shared.update(sessionId) { $0.delete(comment.id) }
            } label: {
                Image(systemName: "trash")
            }
            .paneIconButton(11)
            .help("Delete this comment")
            .accessibilityLabel("Delete comment on \(comment.anchor.path), \(comment.anchor.lineLabel)")
        }
        .padding(.vertical, 5)
    }
}

func sendCommentsLabel(_ count: Int) -> String {
    "Send \(count) Comment\(count == 1 ? "" : "s")"
}
