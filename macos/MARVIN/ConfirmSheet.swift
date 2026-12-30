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
//   │ │ The exact command            │   │
//   │ │ npm test                     │   │
//   │ └──────────────────────────────┘   │
//   │                                    │
//   │ ┌────────── deny message ──────┐   │
//   │ │ Optional reason for denying  │   │
//   │ └──────────────────────────────┘   │
//   │                                    │
//   │            [Deny] [Allow]          │
//   └────────────────────────────────────┘
//
// ## What Allow allows is on the card
//
// Every field of the call is drawn by the shared `ExactAct`: hidden characters
// as marks, what is cut with its count. While something is cut, the button in
// Allow's place opens it (security review M10).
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

private extension ConfirmRequest {
    /// Without a word on its server a tool keeps its own name.
    var toolLabel: String { ToolLabel.plain(toolName, foreign: foreignServer != false) }
    var foreignNote: String? { ToolLabel.foreignNote(toolName, foreign: foreignServer) }
    /// Every field of the call, as the card shows them.
    var parts: [SupervisorActPart] {
        SupervisorCards.parts(tool: toolName, input: input?.act ?? .null, name: title ?? displayName ?? toolLabel)
    }
}

/// Allow, or the way to read what Allow would allow.
@MainActor private struct AllowButton: View {
    let title: String
    var help: String? = nil
    let request: ConfirmRequest
    let locked: Bool
    let read: () -> Void
    let act: () -> Void

    var body: some View {
        if locked {
            Button("Read All of It First…", action: read)
                .buttonStyle(.borderedProminent)
                .help("You can say yes once all of it was on the screen.")
        } else {
            // ⌘⏎, not bare Return: the composer owns Return, and a stray
            // Return must never approve a tool call (audit C8, UX review N-02;
            // ADR-0112 amendment 2026-10-30).
            ConsentButton(title, for: request.toolUseId, action: act)
                .buttonStyle(.borderedProminent)
                .keyboardShortcut(.return, modifiers: .command)
                .help(help ?? "\(title) (⌘⏎)")
        }
    }
}

@MainActor struct ConfirmSheet: View {
    let request: ConfirmRequest
    /// N-02 — "Tab “…” · branch", so the sheet says which worktree it will act in.
    var askedBy: String? = nil
    let onAllow: () -> Void
    let onDeny: (String?) -> Void

    @State private var denyMessage: String = ""
    @State private var isOpen = false
    @Environment(\.dismiss) private var dismiss

    private var locked: Bool { !isOpen && ActParts(request.parts).isCut }

    /// ADR-0036 — Plan mode routes its ExitPlanMode approval through the
    /// confirm pipeline. Allow = approve the plan and start executing;
    /// Deny = keep planning. Rendered as a plan-review card, not a
    /// tool-warning card.
    private var isPlanApproval: Bool { request.toolName == "ExitPlanMode" }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.xl) {
            header
            toolBlock
            if !isPlanApproval {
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
                    : (request.title ?? request.displayName ?? request.toolLabel))
            if let note = request.foreignNote { SupervisorNote(note) }
            if let askedBy {
                Text(ActText.visible(askedBy))
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var toolBlock: some View {
        VStack(alignment: .leading, spacing: 8) {
            // The header's line already says it when the request has no
            // title of its own.
            if !isPlanApproval, (request.title ?? request.displayName) != nil {
                Text(request.toolLabel)
                    .font(MarvinFont.detail.weight(.medium))
                    .foregroundStyle(MarvinTheme.textMuted)
                    .help(request.toolName)
            }
            if let desc = request.description, !desc.isEmpty {
                Text(ActText.visible(desc))
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            ExactAct(parts: request.parts, isOpen: $isOpen, label: isPlanApproval ? "The plan" : "The exact call", cap: 360)
        }
    }

    private func reasonBlock(_ text: String) -> some View {
        HStack(alignment: .top, spacing: 6) {
            Text("Reason:")
                .font(MarvinFont.detail.weight(.semibold))
                .foregroundStyle(MarvinTheme.textMuted)
            Text(ActText.visible(text))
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
            .lineLimit(2...4) // fixed words: this is the user's own field
            .textFieldStyle(.roundedBorder)
        }
    }

    @ViewBuilder private var actions: some View {
        Button(isPlanApproval ? "Keep Planning" : "Deny") {
            onDeny(denyMessage.isEmpty ? nil : denyMessage)
            dismiss()
        }
        .keyboardShortcut(.cancelAction)
        AllowButton(title: isPlanApproval ? "Approve & Execute" : "Allow", request: request, locked: locked, read: { isOpen = true }) {
            onAllow()
            dismiss()
        }
    }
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
    @State var isOpen = false
    @State private var denyOpen = false
    @State private var denyMessage: String = ""
    @FocusState private var reasonFocused: Bool

    private var isPlanApproval: Bool { request.toolName == "ExitPlanMode" }
    /// The tray does not scroll, so a card there shows a shorter start.
    private static let lines = 5
    private var locked: Bool { !isOpen && ActParts(request.parts, most: Self.lines).isCut }

    var body: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.m) {
            HStack(alignment: .firstTextBaseline, spacing: MarvinSpace.m) {
                Image(systemName: isPlanApproval ? "checklist" : "exclamationmark.shield.fill")
                    .foregroundStyle(isPlanApproval ? MarvinTheme.plan : MarvinTheme.warning)
                    .accessibilityHidden(true)
                Text(isPlanApproval ? "MARVIN has a plan" : "MARVIN wants to use a tool")
                    .font(MarvinFont.label.weight(.semibold))
                    .fixedSize()
                // The raw SDK name is the model's word for the call. The card
                // says what it does, and keeps the name in the tooltip (U12).
                if !isPlanApproval {
                    Text(ActText.visible(request.toolLabel))
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                        .help(request.toolName)
                }
                Spacer(minLength: 0)
            }
            if let note = request.foreignNote { SupervisorNote(note) }
            if let askedBy {
                Text(ActText.visible(askedBy))
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .fixedSize(horizontal: false, vertical: true)
            }
            ExactAct(parts: request.parts, isOpen: $isOpen, label: isPlanApproval ? "The plan" : "The exact call", most: Self.lines, cap: 240)
            if let reason = request.reason, !reason.isEmpty {
                Text(ActText.visible(reason))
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
                        .lineLimit(1) // fixed words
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
                AllowButton(title: isPlanApproval ? "Approve & Execute" : "Allow", help: isPlanApproval ? "Approve and execute (⌘⏎)" : "Allow (⌘⏎)",
                            request: request, locked: locked, read: { isOpen = true }, act: onAllow)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .background(MarvinTheme.warning.opacity(0.06))
        // A blocked turn waits on this card; say so (C3). One container with a
        // name so VoiceOver reads which tool before it reads the buttons.
        .accessibilityElement(children: .contain)
        .accessibilityLabel(isPlanApproval ? "Plan approval needed" : "Permission needed for \(request.toolLabel)")
        .announced(isPlanApproval
            ? "MARVIN has a plan and is waiting for your approval."
            : "MARVIN is waiting for permission to use \(request.toolLabel).",
            when: request.toolUseId)
    }
}
