// ConfirmSheet — Phase 2e modal for `confirm.request` events.
//
// When `permissionStrategy: "gated"` is active, the sidecar pauses
// dangerous tool calls and emits a `confirm.request` event. The user
// has to allow or deny before the agent can proceed. Phase 2c
// surfaced these as inline system rows; Phase 2e presents them as
// proper modal sheets so the user can't accidentally miss one.
//
// ## Layout
//
//   ┌────────────────────────────────────┐
//   │ ⚠ MARVIN wants to run a tool       │
//   │                                    │
//   │ Bash · Run npm test                │
//   │ Reason: not on the auto-allow list │
//   │                                    │
//   │ ┌──────────────────────────────┐   │
//   │ │ $ npm test                   │   │
//   │ └──────────────────────────────┘   │
//   │                                    │
//   │ ┌────────── deny message ──────┐   │
//   │ │ Optional reason for denying  │   │
//   │ └──────────────────────────────┘   │
//   │                                    │
//   │            [Deny] [Allow]          │
//   └────────────────────────────────────┘
//
// ## What "Allow Always" doesn't get
//
// ADR-0017's sub-phase table mentions "Allow / Allow always / Deny"
// but the API only supports allow / deny — "allow always" is web-
// side state that auto-allows future calls of the same tool. We
// omit it in the native sheet for now; the web confirm UX is still
// available if the user needs auto-allow behaviour. If we add it,
// it'll need a Settings-side store (`marvin.allowAlways = ["Bash",…]`)
// the bridge consults.

import MARVINLogic
import SwiftUI

@MainActor struct ConfirmSheet: View {
    let request: ConfirmRequest
    /// N-02 — "Tab “…” · branch", so the sheet says which worktree it will act in.
    var askedBy: String? = nil
    let onAllow: () -> Void
    let onDeny: (String?) -> Void

    @State private var denyMessage: String = ""
    @Environment(\.dismiss) private var dismiss

    /// ADR-0036 — Plan mode routes its ExitPlanMode approval through the
    /// confirm pipeline. Allow = approve the plan and start executing;
    /// Deny = keep planning. Rendered as a plan-review card, not a
    /// tool-warning card.
    private var isPlanApproval: Bool { request.toolName == "ExitPlanMode" }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            header
            if isPlanApproval {
                planBlock
            } else {
                toolBlock
                if let reason = request.reason, !reason.isEmpty {
                    reasonBlock(reason)
                }
                denyMessageField
            }
            MarvinSheetFooter { actions }
        }
        .marvinSheet(width: isPlanApproval ? 620 : 520)
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xs) {
            MarvinSheetHeader(
                title: isPlanApproval ? "MARVIN has a plan" : "MARVIN wants to use a tool",
                symbol: isPlanApproval ? "checklist" : "exclamationmark.shield.fill",
                tint: isPlanApproval ? MarvinTheme.plan : MarvinTheme.warning,
                message: isPlanApproval
                    ? "Review it, then start executing or keep planning."
                    : (request.title ?? request.displayName ?? ToolLabel.plain(request.toolName)))
            if let askedBy {
                Text(askedBy)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
        }
    }

    /// The plan the model passed to ExitPlanMode (`input.plan`), rendered as
    /// the Markdown it is (audit finding 6: it showed its `#` and `**`).
    private var planBlock: some View {
        let plan = planText ?? ""
        return ScrollView {
            Group {
                if plan.isEmpty {
                    Text("MARVIN sent no plan text. Keep planning and ask it to write the plan out.")
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .frame(maxWidth: .infinity, alignment: .leading)
                } else {
                    MarkdownView(text: plan, fillWidth: true, baseFont: MarvinFont.body,
                                 baseColor: MarvinTheme.textPrimary, workDir: MarvinBridge.shared.projectWorkDir)
                }
            }
            .padding(MarvinSpace.l)
        }
        .frame(maxHeight: 360)
        .fixedSize(horizontal: false, vertical: true)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(Color(nsColor: .textBackgroundColor).opacity(0.5))
        )
    }

    private var planText: String? {
        guard let input = request.input,
              case let .object(dict) = input,
              case let .string(s) = dict["plan"] ?? .null else {
            return nil
        }
        return s
    }

    /// Reuse the per-tool input renderer from the message list so
    /// the user sees Bash commands as `$ ...`, file edits with the
    /// path, etc. — exactly the same way they'd see it in the chat
    /// list once the call goes through.
    private var toolBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                // The header's line already says it when the request has no
                // title of its own.
                if (request.title ?? request.displayName) != nil {
                    Text(ToolLabel.plain(request.toolName))
                        .font(MarvinFont.detail.weight(.medium))
                        .foregroundStyle(MarvinTheme.textMuted)
                        .help(request.toolName)
                }
                if let desc = request.description, !desc.isEmpty {
                    Text(desc)
                        .font(MarvinFont.label)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(2)
                        .truncationMode(.tail)
                }
            }
            if let input = request.input {
                ConfirmToolInput(name: request.toolName, input: input)
            }
        }
    }

    private func reasonBlock(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 6) {
            Text("Reason:")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            Text(text)
                .font(MarvinFont.detail)
                .foregroundStyle(MarvinTheme.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private var denyMessageField: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Deny message (optional)")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            TextField(
                "Why are you denying? Shown back to the model.",
                text: $denyMessage,
                axis: .vertical
            )
            .lineLimit(2...4)
            .textFieldStyle(.roundedBorder)
        }
    }

    @ViewBuilder private var actions: some View {
        Button(isPlanApproval ? "Keep Planning" : "Deny") {
            onDeny(denyMessage.isEmpty ? nil : denyMessage)
            dismiss()
        }
        .keyboardShortcut(.cancelAction)
        // ⌘⏎, not bare Return — the same rule as `ConfirmCard` (audit C8,
        // UX review N-02): a stray Return must never approve a tool call.
        Button(isPlanApproval ? "Approve & Execute" : "Allow") {
            onAllow()
            dismiss()
        }
        .keyboardShortcut(.return, modifiers: .command)
        .buttonStyle(.borderedProminent)
    }
}

/// Tool input renderer for the confirm sheet. Same shapes as the
/// in-line ToolInputView in ChatMessageRow — duplicated here as a
/// small private struct so the two surfaces can diverge if the
/// confirm sheet's needs (e.g. editable Bash command, diff preview
/// for Edit) outgrow the chat list's needs without breaking either.
/// Phase 2e keeps it terse; future phases polish.
@MainActor struct ConfirmToolInput: View {
    let name: String
    let input: ChatJSON
    /// The tallest a command, a JSON dump or a diff may grow before it
    /// scrolls. Short content takes only its own height.
    var commandCap: CGFloat = 120
    var diffCap: CGFloat = 240

    var body: some View {
        switch name {
        case "Bash":
            bashView
        case "Edit", "Write":
            fileMutationView
        default:
            jsonDumpView
        }
    }

    private var bashView: some View {
        let cmd = stringField("command") ?? prettyJSON(input)
        return ScrollView {
            HStack(alignment: .top, spacing: 6) {
                Text("$")
                    .font(MarvinFont.code.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                Text(cmd)
                    .font(MarvinFont.code)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .textSelection(.enabled)
            }
            .padding(10)
        }
        .frame(maxHeight: commandCap)
        .fixedSize(horizontal: false, vertical: true)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(Color(nsColor: .textBackgroundColor).opacity(0.5))
        )
    }

    private var fileMutationView: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let path = stringField("file_path") ?? stringField("path") {
                Label(path, systemImage: "doc.text")
                    .font(MarvinFont.code)
                    .foregroundStyle(.primary)
                    .textSelection(.enabled)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            if name == "Edit" {
                editDiffView
            } else if name == "Write", let content = stringField("content") {
                writeContentView(content)
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(Color(nsColor: .textBackgroundColor).opacity(0.5))
        )
    }

    /// Edit before/after — two stacked monospaced blocks tinted red
    /// (removed) and green (added). Without this, the user only saw
    /// "Replace N chars with M chars" and had no way to know whether
    /// they were approving a typo fix or a 200-line refactor; the
    /// difference matters for gated mode.
    @ViewBuilder
    private var editDiffView: some View {
        let oldStr = stringField("old_string") ?? ""
        let newStr = stringField("new_string") ?? ""
        let replaceAll = (boolField("replace_all") == true)
        VStack(alignment: .leading, spacing: 4) {
            Text(replaceAll
                 ? "Replace ALL occurrences (\(oldStr.count) → \(newStr.count) characters):"
                 : "Replace (\(oldStr.count) → \(newStr.count) characters):")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    diffBlock(prefix: "-", text: oldStr, color: GitDecorationColor.deleted)
                    diffBlock(prefix: "+", text: newStr, color: GitDecorationColor.added)
                }
            }
            .frame(maxHeight: diffCap)
            .fixedSize(horizontal: false, vertical: true)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip)
                    .fill(MarvinTheme.elevated)
            )
        }
    }

    /// Single colored block of the diff. The leading prefix (-/+)
    /// per line keeps it readable when the user copies the text.
    private func diffBlock(prefix: String, text: String, color: Color) -> some View {
        let lines = text.isEmpty ? ["(empty)"] : text.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
        return VStack(alignment: .leading, spacing: 0) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                HStack(alignment: .top, spacing: 6) {
                    Text(prefix)
                        .font(MarvinFont.detail.monospaced().weight(.semibold))
                        .foregroundStyle(color)
                        .frame(width: 10, alignment: .leading)
                    Text(line.isEmpty ? " " : line)
                        .font(MarvinFont.detail.monospaced())
                        .foregroundStyle(color)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .textSelection(.enabled)
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 1)
            }
        }
        .padding(.vertical, 2)
        .background(color.opacity(0.08))
    }

    /// Write content — the full file body about to be written. Capped
    /// to a reasonable scroll height; the user can copy the whole
    /// thing via textSelection if they want.
    private func writeContentView(_ content: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Write \(content.count) characters to the file:")
                .font(MarvinFont.codeSmall)
                .foregroundStyle(MarvinTheme.textMuted)
            ScrollView {
                Text(content)
                    .font(MarvinFont.detail.monospaced())
                    .foregroundStyle(GitDecorationColor.added)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(8)
                    .textSelection(.enabled)
            }
            .frame(maxHeight: diffCap)
            .fixedSize(horizontal: false, vertical: true)
            .background(
                RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip)
                    .fill(GitDecorationColor.added.opacity(0.08))
            )
        }
    }

    private func boolField(_ key: String) -> Bool? {
        guard case let .object(dict) = input,
              case let .bool(v) = dict[key] ?? .null else {
            return nil
        }
        return v
    }

    private var jsonDumpView: some View {
        ScrollView {
            Text(prettyJSON(input))
                .font(MarvinFont.codeSmall)
                .frame(maxWidth: .infinity, alignment: .leading)
                .textSelection(.enabled)
                .padding(10)
        }
        .frame(maxHeight: commandCap)
        .fixedSize(horizontal: false, vertical: true)
        .background(
            RoundedRectangle(cornerRadius: MarvinTheme.Radius.card)
                .fill(Color(nsColor: .textBackgroundColor).opacity(0.5))
        )
    }

    private func stringField(_ key: String) -> String? {
        guard case let .object(dict) = input,
              case let .string(s) = dict[key] ?? .null else {
            return nil
        }
        return s
    }
}

/// Local pretty-printer mirror — duplicated from ChatMessageRow's
/// private helper because both surfaces need the same output and
/// neither one wants a public dependency on the other.
private func prettyJSON(_ value: ChatJSON) -> String {
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes]
    guard let data = try? encoder.encode(value),
          let text = String(data: data, encoding: .utf8) else {
        return "\(value)"
    }
    return text
}


/// ADR-0112 — a tool confirm is a parallel task, not a modal one: it renders
/// as a card in the tray above the input, never as a sheet over the
/// transcript. Same decision, same inputs, no scrim. The question sheet
/// (ADR-0040) stays a sheet, because it is a form.
@MainActor struct ConfirmCard: View {
    let request: ConfirmRequest
    /// N-02 — "Tab “…” · branch", so the card says which worktree it will act in.
    var askedBy: String? = nil
    let onAllow: () -> Void
    let onDeny: (String?) -> Void
    @State private var denyOpen = false
    @State private var denyMessage: String = ""
    @FocusState private var reasonFocused: Bool

    private var isPlanApproval: Bool { request.toolName == "ExitPlanMode" }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                Image(systemName: isPlanApproval ? "checklist" : "exclamationmark.shield.fill")
                    .foregroundStyle(isPlanApproval ? MarvinTheme.plan : MarvinTheme.warning)
                    .accessibilityHidden(true)
                Text(isPlanApproval ? "MARVIN has a plan" : "MARVIN wants to use a tool")
                    .font(MarvinFont.label.weight(.semibold))
                    .lineLimit(1)
                // The raw SDK name is the model's word for the call. The card
                // says what it does, and keeps the name in the tooltip (U12).
                if !isPlanApproval {
                    Text(ToolLabel.plain(request.toolName))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .lineLimit(1)
                        .help(request.toolName)
                }
                Spacer(minLength: 0)
            }
            if let askedBy {
                Text(askedBy)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            if let input = request.input, !isPlanApproval {
                ConfirmToolInput(name: request.toolName, input: input, commandCap: 112, diffCap: 84)
            }
            if let reason = request.reason, !reason.isEmpty {
                Text(reason)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if denyOpen {
                HStack(spacing: MarvinSpace.s) {
                    TextField("Why? Shown back to the model (optional)", text: $denyMessage)
                        .textFieldStyle(.roundedBorder)
                        .controlSize(.small)
                        .focused($reasonFocused)
                        .onSubmit { onDeny(denyMessage.isEmpty ? nil : denyMessage) }
                    Button("Deny With This Reason") { onDeny(denyMessage.isEmpty ? nil : denyMessage) }
                        .controlSize(.small)
                }
                .onAppear { reasonFocused = true }
            }
            // Actions at the bottom right, as in the sheet: one place to look.
            HStack(spacing: MarvinSpace.m) {
                if !denyOpen && !isPlanApproval {
                    Button("Deny With Reason…") { denyOpen = true }
                        .buttonStyle(.link)
                        .font(MarvinFont.detail)
                        .lineLimit(1)
                        .frame(minHeight: MarvinIcon.hitMinimum)
                }
                Spacer(minLength: 0)
                // Deny acts on the first click; the reason is optional and opens
                // above, not in front of it (audit C9).
                Button(isPlanApproval ? "Keep Planning" : "Deny") {
                    onDeny(denyOpen && !denyMessage.isEmpty ? denyMessage : nil)
                }
                .keyboardShortcut(.cancelAction)
                .help(isPlanApproval ? "Keep planning (Esc)" : "Deny (Esc)")
                // ⌘⏎, not bare Return: the composer owns Return, and a stray
                // Return must never approve a tool call (audit C8; ADR-0112
                // amendment 2026-10-30).
                Button(isPlanApproval ? "Approve & Execute" : "Allow") { onAllow() }
                    .buttonStyle(.borderedProminent)
                    .keyboardShortcut(.return, modifiers: .command)
                    .help(isPlanApproval ? "Approve and execute (⌘⏎)" : "Allow (⌘⏎)")
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(MarvinTheme.warning.opacity(0.06))
        // A blocked turn waits on this card; say so (C3). One container with a
        // name so VoiceOver reads which tool before it reads the buttons.
        .accessibilityElement(children: .contain)
        .accessibilityLabel(isPlanApproval ? "Plan approval needed" : "Permission needed for \(ToolLabel.plain(request.toolName))")
        .announced(isPlanApproval
            ? "MARVIN has a plan and is waiting for your approval."
            : "MARVIN is waiting for permission to use \(ToolLabel.plain(request.toolName)).",
            when: request.toolUseId)
    }
}
