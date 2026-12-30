// ChatMessageRow — SwiftUI row views for the native message list.
//
// Phase 2c. One ChatMessageRow per ChatMessage; per-block sub-views
// inside. Visual style is intentionally minimal — Phase 2d polishes
// the tool-call card layout, syntax-highlights code blocks, and adds
// timestamps; Phase 4 (theme port) brings the OKLCH tokens over from
// the web side. Today: legibility + role differentiation, nothing
// more.
//
// ## Why no NSCollectionView yet
//
// ADR-0017 §5 defers the NSCollectionView decision to "after we have
// real numbers". SwiftUI's List handles a few hundred rows fine; the
// motivation for the migration was the 500-1000+ message case, but
// even there our messages are heavyweight rows with text + tool
// content, not narrow rows where List's per-cell overhead matters.
// We measure when 2c ships against a real session before reaching
// for NSCollectionView.

import SwiftUI
import AppKit
import MARVINLogic

/// `Equatable` is load-bearing (2026-09-03). The list applies `.equatable()`
/// to this row so SwiftUI compares the `ChatMessage` with `==` and skips the
/// body — and the whole stack layout under it — for every row whose message
/// did not change. Without it SwiftUI falls back to its own field-wise
/// comparison, which gives up on `ChatBlock` (an enum with payloads) and
/// treats EVERY row as changed on EVERY streamed event. Sampled at 100 % CPU
/// during a long thinking turn, with the 200-row render window already in
/// place: 1178 of 1306 main-thread samples inside `StackLayout` across the
/// rendered rows, 39 in platform-view measurement, none in MARVIN code — the
/// rows were not being measured expensively, they were all being re-laid-out.
@MainActor struct ChatMessageRow: View, Equatable {
    let message: ChatMessage
    @State private var hovering = false

    nonisolated static func == (a: ChatMessageRow, b: ChatMessageRow) -> Bool { a.message == b.message }

    var body: some View {
        // One context menu over both branches. Copy reads the MODEL, not
        // the rendered view: prose renders through an AppKit `NSTextView`
        // (`RichText`), and whatever is wrong with drag-selection there,
        // "I want to copy this" should not depend on it (user, 2026-08-31:
        // "i can't select the text, reason is i want to copy it from here").
        // It also copies the WHOLE message, which is what dragging across
        // it was trying to achieve.
        Group {
        // User messages right-align in an accent-tinted bubble
        // (chat-UI convention; matches the web `<MessageView>`'s
        // `justify-end` + `bg-[color:var(--color-accent-glow)]`
        // bubble in sidecar/src/components/chat/message-view.tsx).
        // Everything else stays left-aligned with a 56pt role gutter
        // on the left and no bubble — matches the assistant /
        // system / result rendering on the web side.
        if message.isSupervisorTouchedDivider {
            SupervisorTouchedDivider()
        } else if message.role == .user, let mark = message.supervisor {
            // ADR-0127 brief §6.8 — input to the tab, so right-aligned like the
            // user's, but never drawn as the user: no fill, a dashed outline,
            // and the SUPERVISOR label instead of "you".
            HStack(alignment: .top, spacing: 0) {
                Spacer(minLength: 40)
                SupervisorBubble(mark: mark, blocks: message.blocks) { blockView(for: $0) }
            }
            .padding(.vertical, 6)
        } else if message.role == .user, let machine = machineMessage {
            // R2-09 — a job report or a wakeup was delivered as a user turn, but
            // the person did not write it: its own label, no bubble, one line.
            MachineMessageRow(info: machine)
        } else if message.role == .user {
            HStack(alignment: .top, spacing: 6) {
                Spacer(minLength: 40)
                // ADR-0144 — always in the layout, only visible on hover, so
                // hovering never changes a row's size.
                if let turnId = message.turnId {
                    Button {
                        ChatPreviewModel.shared.requestRewind(turnId: turnId)
                    } label: {
                        Image(systemName: "arrow.uturn.backward")
                    }
                    .buttonStyle(.borderless)
                    .frame(width: MarvinIcon.hitMinimum, height: MarvinIcon.hitMinimum)
                    .contentShape(Rectangle())
                    .help("Rewind to here")
                    .accessibilityLabel("Rewind to here")
                    .opacity(hovering ? 1 : 0)
                }
                userBubble
            }
            .padding(.vertical, 6)
            .contentShape(Rectangle())
            .onHover { hovering = $0 }
        } else {
            HStack(alignment: .top, spacing: 10) {
                roleGutter
                    .frame(width: 56, alignment: .topTrailing)
                VStack(alignment: .leading, spacing: MarvinSpace.s) {
                    ForEach(message.blocks) { block in
                        blockView(for: block)
                    }
                    if message.canUndoRewind {
                        Button("Undo Rewind") { ChatPreviewModel.shared.undoRewind() }
                            .controlSize(.small)
                    }
                    if message.isStreaming {
                        HStack(spacing: 6) {
                            ProgressView()
                                .controlSize(.small)
                            Text("streaming…")
                                .font(MarvinFont.codeSmall)
                                .foregroundStyle(MarvinTheme.textMuted)
                        }
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(.vertical, 6)
        }
        }
        .layoutOscillationProbe("transcript-row \(message.id.prefix(8)) \(message.role)")
        .contextMenu {
            Button("Copy Message") {
                NSPasteboard.general.clearContents()
                NSPasteboard.general.setString(plainText, forType: .string)
            }
            .disabled(plainText.isEmpty)
            if message.role == .user, message.supervisor == nil, machineMessage == nil, let turnId = message.turnId {
                Button("Rewind to here…") { ChatPreviewModel.shared.requestRewind(turnId: turnId) }
            }
        }
    }

    /// The machine-originated user turn this message is, if it is one
    /// (`MachineMessage`): a single text block whose author the engine names, or
    /// that opens with its wakeup header or job report.
    private var machineMessage: MachineMessage? {
        guard message.blocks.count == 1, case .text(_, let text) = message.blocks[0] else { return nil }
        return MachineMessage.of(text, author: message.author)
    }

    /// User message bubble — accent-tinted rounded rectangle with
    /// the "you" label above the text. The bubble itself sizes to
    /// content; ChatMessageRow's outer HStack provides the
    /// minLength: 40 left spacer so a long user line doesn't span
    /// the entire pane width (would visually fight with the
    /// assistant's left-aligned blocks).
    private var userBubble: some View {
        VStack(alignment: .trailing, spacing: 4) {
            Text("you")
                .font(MarvinFont.codeSmall)
                .tracking(2)
                .textCase(.uppercase)
                .foregroundStyle(MarvinTheme.accentText)
            VStack(alignment: .leading, spacing: 8) {
                ForEach(message.blocks) { block in
                    blockView(for: block)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        // Neutral lifted card, not an accent-tinted one. Background-job
        // completion prompts (ADR-0038) are injected as USER messages, so
        // with the old accent tint every job report rendered as a large
        // navy block — the "weird colors" finding, 2026-08-29.
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.panel, style: .continuous)
                .fill(MarvinTheme.elevated)
                .overlay(
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.panel, style: .continuous)
                        .stroke(MarvinTheme.border, lineWidth: 1)
                )
        )
    }

    /// Role label down the left gutter — keeps the message body
    /// flush so long text reads cleanly. Tinted by role.
    private var roleGutter: some View {
        Text(roleLabel)
            .font(MarvinFont.codeSmall)
            .foregroundStyle(roleColor)
    }

    private var roleLabel: String {
        switch message.role {
        case .user: "you"
        case .assistant: "marvin"
        case .system: "system"
        case .result: "—"
        }
    }

    private var roleColor: Color {
        switch message.role {
        case .user: MarvinTheme.accentText
        case .assistant: MarvinTheme.textPrimary
        case .system: MarvinTheme.textMuted
        case .result: MarvinTheme.textMuted.opacity(0.7)
        }
    }

    /// This message as plain text for the clipboard.
    ///
    /// Reads the MODEL, not the rendered view, so copying works regardless
    /// of what drag-selection does in the AppKit text view underneath.
    private var plainText: String {
        MessagePlainText.joined(message.blocks.map { block in
            switch block {
            case .text(_, let text):
                return .text(text)
            case .thinking(_, let text, let redacted):
                return .thinking(text, redacted: redacted)
            case .toolCall(_, let name, let input, _):
                return .toolCall(name: name, input: input?.summaryLine(tool: name))
            case .orphanToolResult, .unknown:
                return .unknown
            }
        })
    }

    @ViewBuilder
    private func blockView(for block: ChatBlock) -> some View {
        switch block {
        case .text(_, let text):
            // ADR-0036 — a Plan-mode plan contains a `# Plan` heading
            // (prompt contract). Render the plan portion as the structured
            // Cursor-style card; any diagnosis prose the model wrote BEFORE
            // the heading stays as normal text above it. Content-shaped, so
            // it also fires on transcript replay.
            if message.role == .assistant, let parts = PlanCard.split(text) {
                if !parts.preamble.isEmpty {
                    TextBlockView(text: parts.preamble, role: message.role)
                }
                PlanCardView(text: parts.plan)
            } else {
                TextBlockView(text: text, role: message.role)
            }
        case .toolCall(let id, let name, let input, let result):
            if let mark = message.supervisorAnswers[id] {
                VStack(alignment: .leading, spacing: 4) {
                    ToolCallBlockView(name: name, input: input, result: result)
                    SupervisorAnsweredChip(mark: mark)
                }
            } else {
                ToolCallBlockView(name: name, input: input, result: result)
            }
        case .orphanToolResult(_, let toolUseId, let output, let isError):
            OrphanToolResultBlockView(toolUseId: toolUseId, output: output, isError: isError)
        case .thinking(_, let text, let redacted):
            ThinkingBlockView(text: text, redacted: redacted)
        case .unknown(_, let kind, let raw):
            UnknownBlockView(kind: kind, raw: raw)
        }
    }
}

/// A line the system wrote into the person's turn (a finished job, a scheduled
/// wakeup). Quiet on purpose: muted, left-aligned, one line with the exit code,
/// and the full report one click away. Never the "you" bubble (R2-09).
@MainActor private struct MachineMessageRow: View {
    let info: MachineMessage
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button {
                MarvinMotion.with(.easeOut(duration: 0.15)) { open.toggle() }
            } label: {
                HStack(spacing: 6) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .semibold))
                        .rotationEffect(.degrees(open ? 90 : 0))
                        .frame(width: 10)
                    Text(info.label)
                        .font(MarvinFont.codeSmall)
                        .lineLimit(1)
                        .fixedSize()
                    Text(info.headline)
                        .font(MarvinFont.detail)
                        .lineLimit(1)
                        .truncationMode(.tail)
                    Spacer(minLength: 0)
                }
                .frame(minHeight: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("\(info.label): \(info.headline)")
            .accessibilityHint(open ? "Hide the report" : "Show the report")
            if open {
                Text(info.detail)
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 16)
            }
        }
        .foregroundStyle(MarvinTheme.textMuted)
        .padding(.vertical, 4)
    }
}

// MARK: - Per-block subviews

@MainActor private struct TextBlockView: View {
    let text: String
    let role: ChatRole

    var body: some View {
        // User-bubble text sizes to content (the bubble's outer
        // RoundedRectangle wraps to whichever is smaller: text
        // intrinsic width or the row's available width). Assistant
        // / system / result text fills the row width so long
        // paragraphs wrap naturally without ragged-right edges.
        let isInBubble = (role == .user)
        // Assistant/system/result output is markdown — headings, fenced code,
        // pipe tables, lists — and used to render as literal syntax. The user's
        // own message stays plain: they typed it, so showing it back
        // reinterpreted (a leading `#` becoming a heading) would misrepresent
        // what they sent.
        if isInBubble {
            // A pasted image is carried as an `@/abs/path.png` token, so the
            // bubble used to show the raw path — the preview vanished at
            // exactly the moment the user pressed send (2026-08-30). Render the
            // picture, the way the composer chip already does.
            if AttachmentMentions.containsImage(text) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(Array(AttachmentMentions.split(text).enumerated()), id: \.offset) { _, segment in
                        switch segment {
                        case .text(let body):
                            let trimmed = body.trimmingCharacters(in: .whitespacesAndNewlines)
                            if !trimmed.isEmpty {
                                Text(trimmed)
                                    .font(MarvinFont.body)
                                    .foregroundStyle(.primary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        case .image(let path):
                            SentAttachmentImage(path: path)
                        }
                    }
                }
            } else {
                Text(text)
                    .font(MarvinFont.body)
                    .foregroundStyle(.primary)
                    .frame(maxWidth: nil, alignment: .leading)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        } else {
            MarkdownView(
                // The scope-met sentinel is a signal for the chip strip, not
                // part of the message (U1: it printed as visible text).
                text: ScopeMetDetector.displayText(text),
                fillWidth: true,
                baseFont: role == .system || role == .result ? MarvinFont.detail : MarvinFont.body,
                baseColor: role == .system || role == .result ? MarvinTheme.textMuted : .primary,
                workDir: MarvinBridge.shared.projectWorkDir
            )
        }
    }
}

/// One image attachment inside a sent user message.
///
/// Falls back to the plain `@path` token when the file will not load — a
/// mention of a deleted or non-image file must still read correctly rather
/// than leaving a blank gap.
@MainActor private struct SentAttachmentImage: View {
    let path: String

    var body: some View {
        if let thumb = AttachmentThumbnail.image(forPath: path, maxEdge: AttachmentThumbnail.bubbleMaxEdge) {
            Image(nsImage: thumb)
                .resizable()
                .interpolation(.high)
                .aspectRatio(contentMode: .fit)
                .frame(maxWidth: 320, maxHeight: 220, alignment: .leading)
                .clipShape(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous))
                .overlay(
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.card, style: .continuous)
                        .stroke(MarvinTheme.border, lineWidth: 0.5)
                )
                .contentShape(Rectangle())
                .onTapGesture {
                    QuickLookCoordinator.shared.show(url: URL(fileURLWithPath: path))
                }
                .onHover { inside in
                    if inside { NSCursor.pointingHand.push() } else { NSCursor.pop() }
                }
                .help("\((path as NSString).lastPathComponent) — click to preview")
                .accessibilityLabel("Attached image \((path as NSString).lastPathComponent)")
                .accessibilityAddTraits(.isButton)
                .accessibilityAction(named: "Preview") {
                    QuickLookCoordinator.shared.show(url: URL(fileURLWithPath: path))
                }
        } else {
            Text("@\(path)")
                .font(MarvinFont.code)
                .foregroundStyle(MarvinTheme.textMuted)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

// MARK: - Tool-call card (Phase 2d)

/// The kind of one tool call, carried by a glyph and a tint. The tint once
/// used the outcome hues — Bash orange, Edit green — which collided with the
/// Outcome Color Rule: green, orange and red mean what happened (a green check
/// beside an orange Bash block). The kinds now use teal, blue, indigo and
/// purple, never green, orange or red, so the check and the failure stroke
/// still read as outcome (critique U10, tint restored by request).
private enum ToolStyle {
    case execute    // Bash, Task, AskUserQuestion — actions that run
    case read       // Read, Grep, Glob — read-only inspection
    case write      // Edit, Write, NotebookEdit — file mutations
    case web        // WebFetch, WebSearch — external IO
    case other      // anything we haven't mapped yet

    var tint: Color {
        switch self {
        // Per-scheme hexes, not the system colours: the system teal / purple
        // on their own 0.15 fill measure ~2.5-3.5:1 in light. These are all
        // >= 4.5:1 for the caption label on its badge fill.
        case .execute: MarvinTheme.adaptive(dark: "4FC9DD", light: "0B6B7D")
        case .read: MarvinTheme.adaptive(dark: "6AAEFF", light: "0A4FB8")
        case .write: MarvinTheme.adaptive(dark: "A3A1F9", light: "4338B8")
        case .web: MarvinTheme.adaptive(dark: "CB94F4", light: "7B2FB0")
        case .other: MarvinTheme.textMuted
        }
    }

    var symbol: String {
        switch self {
        case .execute: "terminal"
        case .read: "doc.text.magnifyingglass"
        case .write: "pencil"
        case .web: "globe"
        case .other: "wrench.and.screwdriver"
        }
    }

    static func forName(_ name: String) -> ToolStyle {
        switch name {
        case "Bash", "Task", "AskUserQuestion": .execute
        case "Read", "Grep", "Glob", "ListMcpResourcesTool": .read
        case "Edit", "Write", "NotebookEdit": .write
        case "WebFetch", "WebSearch": .web
        default: .other
        }
    }
}

/// Unified call+result card. Header shows the tool name pill, a
/// one-line summary of the input, a status pip (running / done /
/// errored), and a chevron. Expanded body shows the full input
/// dump and (when arrived) the full output.
@MainActor private struct ToolCallBlockView: View {
    let name: String
    let input: ChatJSON?
    let result: ChatToolResult?

    @State private var expanded = false

    private var style: ToolStyle { ToolStyle.forName(name) }
    private var isPending: Bool { result == nil }
    private var isErrored: Bool { result?.isError == true }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.s) {
            header
            if expanded {
                expandedBody
            } else if isErrored, let result {
                // Errors get a one-line preview even when collapsed —
                // a red toolCall is surprising enough to warrant
                // visibility without forcing the user to expand.
                Text(result.output)
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.danger)
                    .lineLimit(2)
                    .truncationMode(.tail)
                    .textSelection(.enabled)
            }
        }
        .padding(.horizontal, MarvinSpace.m)
        .padding(.vertical, MarvinSpace.xs)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(MarvinTheme.elevated)
        )
        .overlay(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .strokeBorder(isErrored ? MarvinTheme.danger.opacity(0.4) : MarvinTheme.border, lineWidth: 1)
        )
    }

    /// The whole line opens and closes the card: the chevron alone was a
    /// target 14 pt high (audit finding 5).
    private var header: some View {
        Button {
            MarvinMotion.with(.easeOut(duration: 0.12)) { expanded.toggle() }
        } label: {
            HStack(spacing: MarvinSpace.m) {
                HStack(spacing: MarvinSpace.xs) {
                    Image(systemName: style.symbol)
                        .font(.system(size: 10))
                        .accessibilityHidden(true)
                    Text(ToolSummary.badge(name))
                        .font(MarvinFont.codeSmall.weight(.semibold))
                        .lineLimit(1)
                }
                .padding(.horizontal, MarvinSpace.s)
                .padding(.vertical, MarvinSpace.xxs)
                .background(
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip)
                        .fill(style.tint.opacity(0.15))
                )
                .foregroundStyle(MarvinTheme.onWash(style.tint))
                .fixedSize()
                Text(inputSummary)
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(1)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                statusPip
                Image(systemName: expanded ? "chevron.down" : "chevron.right")
                    .font(.system(size: 9, weight: .semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .frame(width: 10)
                    .accessibilityHidden(true)
            }
            .frame(minHeight: MarvinIcon.hitMinimum)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(expanded ? "Hide details" : "\(name): show details")
        .accessibilityLabel("\(name) \(inputSummary)")
        .accessibilityValue("\(statusWord), \(expanded ? "expanded" : "collapsed")")
    }

    private var statusWord: String {
        isPending ? "running" : (isErrored ? "failed" : "done")
    }

    /// Tiny status indicator: spinner while pending, dot once done.
    @ViewBuilder
    private var statusPip: some View {
        if isPending {
            ProgressView()
                .controlSize(.mini)
                .accessibilityLabel("Running")
        } else if isErrored {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(MarvinTheme.danger)
                .font(MarvinFont.detail)
                .accessibilityLabel("Failed")
        } else {
            Image(systemName: "checkmark")
                .foregroundStyle(MarvinTheme.success)
                .font(MarvinFont.detail.weight(.semibold))
                .accessibilityLabel("Done")
        }
    }

    @ViewBuilder
    private var expandedBody: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let input {
                ToolInputView(name: name, input: input)
            }
            if let result {
                ToolOutputView(output: result.output, isError: result.isError)
            }
        }
        .padding(.top, 4)
    }

    /// One-line preview for the collapsed header. Picks the most
    /// useful field per tool — `command` for Bash, `file_path` for
    /// file tools, `pattern` for Grep, `url` for web. Falls back to
    /// the first-line of the full JSON.
    private var inputSummary: String {
        input?.summaryLine(tool: name) ?? ""
    }
}

extension ChatJSON {
    /// The most useful single line of a tool's input, decided by `ToolSummary`
    /// (MARVINLogic, tested).
    ///
    /// Shared by the collapsed tool header and the row's Copy command, so
    /// what you copy is what you were looking at.
    func summaryLine(tool: String) -> String? {
        guard case let .object(dict) = self else {
            return prettyJSON(self).split(separator: "\n").first.map(String.init)
        }
        var fields: [String: String] = [:]
        for (key, value) in dict {
            if case let .string(s) = value { fields[key] = s }
        }
        var todos: [ToolSummary.Todo] = []
        if case let .array(items)? = dict["todos"] {
            todos = items.compactMap { item in
                guard case let .object(o) = item,
                      case let .string(content)? = o["content"],
                      case let .string(status)? = o["status"] else { return nil }
                var active: String?
                if case let .string(a)? = o["activeForm"] { active = a }
                return ToolSummary.Todo(content: content, status: status, activeForm: active)
            }
        }
        var question: String?
        if case let .array(list)? = dict["questions"], case let .object(first)? = list.first,
           case let .string(q)? = first["question"] {
            question = q
        }
        return ToolSummary.line(tool: tool, fields: fields, todos: todos, question: question)
    }
}

/// Tool-aware input renderer. Bash gets a `$ command` shell prompt
/// style; Edit / Write / Read show the file path on its own line
/// followed by the rest of the input fields; everything else gets
/// the pretty JSON dump.
@MainActor private struct ToolInputView: View {
    let name: String
    let input: ChatJSON

    var body: some View {
        switch name {
        case "Bash":
            bashView
        case "Edit", "Write":
            fileMutationView
        case "Read", "Glob":
            fileReadView
        case "Grep":
            grepView
        default:
            jsonDumpView
        }
    }

    private var bashView: some View {
        let cmd = stringField("command") ?? prettyJSON(input)
        return HStack(alignment: .top, spacing: 6) {
            Text("$")
                .font(MarvinFont.codeSmall.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            Text(cmd)
                .font(MarvinFont.codeSmall)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
        }
    }

    private var fileMutationView: some View {
        VStack(alignment: .leading, spacing: 4) {
            if let path = stringField("file_path") ?? stringField("path") {
                Label(path, systemImage: "doc.text")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            // For Edit, show old_string → new_string lengths only —
            // the full strings are usually big and the user has to
            // expand the result to see effect anyway.
            if name == "Edit" {
                let oldLen = stringField("old_string")?.count ?? 0
                let newLen = stringField("new_string")?.count ?? 0
                Text("Edit: \(oldLen) → \(newLen) chars")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
            if name == "Write", let content = stringField("content") {
                Text("Write: \(content.count) chars")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        }
    }

    private var fileReadView: some View {
        let path = stringField("file_path") ?? stringField("path") ?? stringField("pattern") ?? "?"
        return Label(path, systemImage: name == "Glob" ? "doc.on.doc" : "doc.text.magnifyingglass")
            .font(MarvinFont.codeSmall)
            .foregroundStyle(MarvinTheme.textMuted)
    }

    private var grepView: some View {
        VStack(alignment: .leading, spacing: 2) {
            if let pattern = stringField("pattern") {
                Text("/\(pattern)/")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
            }
            if let path = stringField("path") {
                Text("in \(path)")
                    .font(MarvinFont.codeSmall)
                    .foregroundStyle(MarvinTheme.textMuted)
            }
        }
    }

    private var jsonDumpView: some View {
        Text(prettyJSON(input))
            .font(MarvinFont.codeSmall)
            .foregroundStyle(MarvinTheme.textMuted)
            .frame(maxWidth: .infinity, alignment: .leading)
            .textSelection(.enabled)
    }

    /// Pull a single string field out of an object input. Used by
    /// the per-tool views; nil when the field isn't present or the
    /// input isn't an object.
    private func stringField(_ key: String) -> String? {
        guard case let .object(dict) = input,
              case let .string(s) = dict[key] ?? .null else {
            return nil
        }
        return s
    }
}

/// Tool output renderer. Truncates long outputs with a show-all
/// toggle; renders errors red.
@MainActor private struct ToolOutputView: View {
    let output: String
    let isError: Bool

    @State private var expanded = false
    private let inlineLimit = 800

    var body: some View {
        let truncated = output.count > inlineLimit && !expanded
        let visible = truncated ? String(output.prefix(inlineLimit)) + "…" : output

        VStack(alignment: .leading, spacing: 4) {
            Text(visible)
                .font(MarvinFont.codeSmall)
                .foregroundStyle(isError ? MarvinTheme.danger : MarvinTheme.textMuted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(8)
                .background(
                    RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                        .fill(MarvinTheme.elevated)
                )
                .textSelection(.enabled)
            if output.count > inlineLimit {
                Button(expanded ? "Show less" : "Show all (\(output.count) characters)") {
                    MarvinMotion.with(.easeOut(duration: 0.12)) { expanded.toggle() }
                }
                .buttonStyle(.borderless)
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(minHeight: MarvinIcon.hitMinimum)
            }
        }
    }
}

/// Defensive renderer for a tool_result that arrived without a
/// matching tool_use. Surfaces the output so we don't lose data on
/// out-of-order delivery.
@MainActor private struct OrphanToolResultBlockView: View {
    let toolUseId: String
    let output: String
    let isError: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Tool result with no matching call")
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .help("use_id \(toolUseId)")
            ToolOutputView(output: output, isError: isError)
        }
        .padding(.vertical, 2)
    }
}

/// Extended thinking, collapsed by default.
///
/// Reasoning is long and it is not the answer, so it stays out of the way —
/// but it is not noise either, and it certainly is not what it used to
/// render as: `unhandled block: thinking` over a struct dump whose `text`
/// was nil. One dim disclosure row, expandable, matching how the tool cards
/// already hide their payload.
@MainActor private struct ThinkingBlockView: View {
    let text: String
    let redacted: Bool
    @State private var expanded = false

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Button {
                if !redacted { expanded.toggle() }
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: "brain")
                        .font(.system(size: 10))
                    Text(redacted ? "thinking (redacted)" : "thinking")
                        .font(MarvinFont.codeSmall)
                    if !redacted {
                        Image(systemName: expanded ? "chevron.down" : "chevron.right")
                            .font(.system(size: 9))
                    }
                }
                .foregroundStyle(MarvinTheme.textMuted)
                .frame(minHeight: MarvinIcon.hitMinimum)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(redacted)
            .help(redacted
                  ? "This reasoning was encrypted by the API — there is nothing to show."
                  : "The model's reasoning for this step.")
            if expanded && !text.isEmpty {
                Text(text)
                    .font(MarvinFont.detail)
                    .italic()
                    .foregroundStyle(MarvinTheme.textMuted)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .padding(.leading, 15)
            }
        }
        .padding(.vertical, 2)
    }
}

@MainActor private struct UnknownBlockView: View {
    let kind: String
    let raw: String

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Content MARVIN cannot show yet: \(kind)")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
            Text(raw)
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
                .lineLimit(3)
                .truncationMode(.tail)
                .textSelection(.enabled)
        }
        .padding(.vertical, 2)
    }
}

/// Pretty-print a ChatJSON value as a stable, human-readable string.
/// Used by the tool-use input dump + the input-summary fallback.
private func prettyJSON(_ value: ChatJSON) -> String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    guard let data = try? encoder.encode(value),
          let text = String(data: data, encoding: .utf8) else {
        return "\(value)"
    }
    return text
}

// MARK: - Supervisor marking (ADR-0127 brief §6.8)

/// The supervisor's message: the user bubble's geometry (radius 12, 12 × 8
/// padding) with no fill and a 1 pt dashed `textMuted` stroke — solid under
/// Increase Contrast. Shape, label and glyph carry the difference; no hue.
@MainActor struct SupervisorBubble<Block: View>: View {
    let mark: SupervisorMessageMark
    let blocks: [ChatBlock]
    @ViewBuilder let block: (ChatBlock) -> Block
    @Environment(\.colorSchemeContrast) private var contrast
    @State private var groundsOpen = false

    var body: some View {
        VStack(alignment: .trailing, spacing: 4) {
            HStack(spacing: 4) {
                Image(systemName: "binoculars").font(MarvinFont.detail)
                Text("supervisor")
                    .font(MarvinFont.codeSmall)
                    .tracking(2)
                    .textCase(.uppercase)
            }
            .foregroundStyle(MarvinTheme.textMuted)
            VStack(alignment: .leading, spacing: 8) {
                ForEach(blocks) { block($0) }
            }
            HStack(spacing: 4) {
                Text(footer).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted)
                if !mark.grounds.isEmpty {
                    Button("· grounds \(mark.grounds.count)") { groundsOpen.toggle() }
                        .buttonStyle(.link)
                        .font(MarvinFont.detail)
                        .accessibilityLabel("Show \(mark.grounds.count) grounds")
                }
            }
            if groundsOpen { SupervisorGroundsList(grounds: mark.grounds) }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.panel, style: .continuous)
                .stroke(MarvinTheme.textMuted.opacity(contrast == .increased ? 1 : 0.6),
                        style: StrokeStyle(lineWidth: 1, dash: contrast == .increased ? [] : [4, 3]))
        )
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Supervisor message, not from you: " + MessagePlainText.joined(blocks.map {
            if case .text(_, let t) = $0 { return .text(t) }
            return .unknown
        }))
    }

    private var footer: String {
        let kind = mark.kind == "first-message" ? "first message" : mark.kind
        return mark.editedByUser ? "\(kind) · edited by you" : kind
    }
}

/// "answered by supervisor" / "allowed by" / "denied by" — on a tool call the
/// supervisor decided. A user's answer carries no chip: absence means the user.
@MainActor struct SupervisorAnsweredChip: View {
    let mark: SupervisorAnswerMark
    @State private var open = false

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Button {
                if !mark.grounds.isEmpty { open.toggle() }
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "binoculars")
                    Text(SupervisorEnvelope.answeredChip(decision: mark.decision, isQuestion: mark.isQuestion))
                    if !mark.grounds.isEmpty {
                        Image(systemName: open ? "chevron.down" : "chevron.right").font(.system(size: 9, weight: .semibold))
                    }
                }
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .padding(.horizontal, 6)
                .padding(.vertical, 2)
                .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).stroke(MarvinTheme.border, lineWidth: 1))
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(mark.isQuestion ? "Answered by the supervisor, not by you"
                                : (mark.decision == "deny" ? "Denied by the supervisor, not by you" : "Allowed by the supervisor, not by you"))
            if open { SupervisorGroundsList(grounds: mark.grounds).padding(.leading, 6) }
        }
    }
}

/// Full-width meta divider, once per turn: the stricter gate is on.
@MainActor struct SupervisorTouchedDivider: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Rectangle().fill(MarvinTheme.border).frame(height: 1)
            HStack(spacing: 4) {
                Image(systemName: "binoculars").font(MarvinFont.detail)
                Text(SupervisorEnvelope.touchedDivider).font(MarvinFont.detail)
            }
            .foregroundStyle(MarvinTheme.textMuted)
            .fixedSize(horizontal: false, vertical: true)
        }
        .padding(.vertical, 6)
        .accessibilityElement(children: .combine)
        .accessibilityLabel(SupervisorEnvelope.touchedDivider)
    }
}
