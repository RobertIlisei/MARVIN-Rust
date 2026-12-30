// AskQuestionSheet — ADR-0040. Interactive AskUserQuestion.
//
// The model's built-in `AskUserQuestion` tool arrives through the same
// confirm channel as gated tool confirms (sdk-runner routes it there in every
// mode — it can never be auto-answered). Instead of the generic Allow/Deny
// `ConfirmSheet`, an AskUserQuestion confirm is rendered here: each question
// with its options as clickable rows (label + description), single- or
// multi-select, plus an "Other" free-text the harness normally adds itself.
//
// Submitting returns the choice to the model as the tool RESULT via the
// confirm response's `updatedInput` (the AskUserQuestionOutput shape:
// `{ questions: <echo>, answers: { <question text>: <label(s)> } }`). Skipping
// denies with a nudge to proceed on the model's own recommendation, so the
// turn never hangs.
//
// The form itself is `AskForm` (MARVINLogic): nothing that was asked is dropped,
// and a pick is an option's id.

import MARVINLogic
import SwiftUI

// MARK: - Sheet

@MainActor struct AskQuestionSheet: View {
    let request: ConfirmRequest
    /// Allow with the AskUserQuestionOutput `updatedInput`.
    let onSubmit: ([String: Any]) -> Void
    /// Deny — "you decide", proceed on MARVIN's recommendation.
    let onSkip: () -> Void

    /// question id → chosen option ids (a Set so multi-select is natural; a
    /// single-select question just holds 0 or 1).
    @State private var picked: [String: Set<String>] = [:]
    /// question id → free-text for the auto-added "Other" choice.
    @State private var otherText: [String: String] = [:]
    @State private var isOpen = false

    private var form: AskForm { AskForm(request.input?.act ?? .null) }

    private func otherChosen(_ q: AskQuestion) -> Bool { !(otherText[q.id]?.trimmingCharacters(in: .whitespaces).isEmpty ?? true) }

    /// What the form could not read, or does not know, and where it stood.
    private func unread(_ form: AskForm) -> [SupervisorActPart] {
        form.unread + form.questions.flatMap { q in
            q.unread.map { .init("\(q.header): \($0.title)", $0.text, isCode: true) }
                + q.options.flatMap { o in o.unread.map { .init("\(o.label): \($0.title)", $0.text, isCode: true) } }
        }
    }

    var body: some View {
        let form = form, unread = unread(form)
        return VStack(alignment: .leading, spacing: 0) {
            header
            MarvinDivider()
            ScrollView {
                VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                    ForEach(form.questions) { questionBlock($0) }
                    ExactUnread(parts: unread, isOpen: $isOpen)
                    if form.questions.isEmpty {
                        Text("MARVIN asked a question, but its options couldn't be read. Skip to let it proceed.")
                            .font(MarvinFont.label)
                            .foregroundStyle(MarvinTheme.textMuted)
                    }
                }
                .padding(MarvinSpace.sheet)
            }
            MarvinDivider()
            footer(form, locked: !isOpen && ActParts(unread).isCut)
        }
        .frame(width: 520)
        .frame(maxHeight: 600)
    }

    private var header: some View {
        MarvinSheetHeader(title: "MARVIN needs your decision",
                          symbol: "questionmark.circle.fill",
                          tint: MarvinTheme.warning)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(MarvinSpace.sheet)
    }

    @ViewBuilder
    private func questionBlock(_ q: AskQuestion) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(ActText.visible(q.header))
                    .font(MarvinFont.detail.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                if q.multiSelect {
                    Text("· choose any number")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }
            Text(ActText.visible(q.question))
                .font(MarvinFont.headline)
                .fixedSize(horizontal: false, vertical: true)
            ForEach(q.options) { opt in
                optionRow(q, opt)
            }
            otherRow(q)
        }
        // The options are the answer to this question: group them under it so
        // VoiceOver reads "<question>, group" before the first choice (C5).
        .accessibilityElement(children: .contain)
        .accessibilityLabel(q.question)
    }

    private func optionRow(_ q: AskQuestion, _ opt: AskOption) -> some View {
        let chosen = picked[q.id]?.contains(opt.id) ?? false
        return Button {
            toggle(q, opt)
        } label: {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: selectionIcon(multi: q.multiSelect, on: chosen))
                    .foregroundStyle(chosen ? Color.accentColor : MarvinTheme.textMuted)
                    .font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text(ActText.visible(opt.label))
                        .font(MarvinFont.label.weight(.medium))
                        .foregroundStyle(MarvinTheme.textPrimary)
                        .fixedSize(horizontal: false, vertical: true)
                    if !opt.description.isEmpty {
                        Text(ActText.visible(opt.description))
                            .font(MarvinFont.detail)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let preview = opt.preview, !preview.isEmpty {
                        ExactText(text: ActText(preview), color: MarvinTheme.textMuted)
                            .padding(6)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.chip).fill(Color(nsColor: .textBackgroundColor).opacity(0.5)))
                    }
                }
                Spacer(minLength: 0)
            }
            .padding(8)
            .background(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).fill(chosen ? Color.accentColor.opacity(0.10) : MarvinTheme.elevated))
            .overlay(RoundedRectangle(cornerRadius: MarvinTheme.Radius.card).strokeBorder(chosen ? Color.accentColor : MarvinTheme.border, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        // Selection was an SF Symbol and a tint; say it (C5). One element per
        // option, announced as "<label>, <description>, selected".
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(chosen ? [.isButton, .isSelected] : [.isButton])
    }

    /// The "Other" free-text choice the harness adds automatically.
    private func otherRow(_ q: AskQuestion) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: otherChosen(q) ? "largecircle.fill.circle" : "circle")
                .foregroundStyle(otherChosen(q) ? Color.accentColor : MarvinTheme.textMuted)
                .font(.system(size: 13))
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text("Other")
                    .font(MarvinFont.label.weight(.medium))
                TextField("Type your own answer…", text: Binding(
                    get: { otherText[q.id] ?? "" },
                    set: { newValue in
                        otherText[q.id] = newValue
                        // Typing in Other clears single-select picks so the two
                        // don't both submit; multi-select keeps its picks.
                        if !q.multiSelect, !newValue.trimmingCharacters(in: .whitespaces).isEmpty {
                            picked[q.id] = []
                        }
                    }
                ))
                .textFieldStyle(.roundedBorder)
                .font(MarvinFont.label)
            }
            Spacer(minLength: 0)
        }
        .padding(8)
    }

    private func footer(_ form: AskForm, locked: Bool) -> some View {
        MarvinSheetFooter(leading: {
            Button("Skip — You Decide") { onSkip() }
                .help("Let MARVIN proceed using its own recommended option.")
        }, actions: {
            if locked {
                Button("Read All of It First…") { isOpen = true }
                    .buttonStyle(.borderedProminent)
                    .help("You can answer once all of it was on the screen.")
            } else {
                // ⌘⏎, not bare Return: the "Other" field owns Return.
                ConsentButton("Send Choice", for: request.toolUseId) { submit(form) }
                    .keyboardShortcut(.return, modifiers: [.command])
                    .buttonStyle(.borderedProminent)
                    .disabled(!form.isAnswered(picked: picked, other: otherText))
                    .help("Send your choice (⌘⏎)")
            }
        })
        .padding(MarvinSpace.l)
    }

    // MARK: - Selection logic

    private func selectionIcon(multi: Bool, on: Bool) -> String {
        if multi { return on ? "checkmark.square.fill" : "square" }
        return on ? "largecircle.fill.circle" : "circle"
    }

    private func toggle(_ q: AskQuestion, _ option: AskOption) {
        var set = picked[q.id] ?? []
        if q.multiSelect {
            if set.contains(option.id) { set.remove(option.id) } else { set.insert(option.id) }
        } else {
            set = [option.id]
            otherText[q.id] = ""  // single-select option supersedes Other
        }
        picked[q.id] = set
    }

    // MARK: - Submit → AskUserQuestionOutput

    private func submit(_ form: AskForm) {
        // Echo the original questions back alongside the answers — the SDK
        // builds the tool result (AskUserQuestionOutput) from updatedInput.
        var updated: [String: Any] = ["answers": form.answers(picked: picked, other: otherText)]
        if let qs = chatJSONToAny(request.input), case let dict as [String: Any] = qs,
           let questionsAny = dict["questions"] {
            updated["questions"] = questionsAny
        }
        onSubmit(updated)
    }
}

/// Convert a ChatJSON value into a Foundation JSON object (`Any`) suitable for
/// `JSONSerialization` — used to echo the original `questions` back verbatim.
private func chatJSONToAny(_ value: ChatJSON?) -> Any? {
    guard let value else { return nil }
    switch value {
    case .null: return NSNull()
    case .bool(let b): return b
    case .number(let n): return n
    case .string(let s): return s
    case .array(let a): return a.compactMap { chatJSONToAny($0) }
    case .object(let o):
        var out: [String: Any] = [:]
        for (k, v) in o { out[k] = chatJSONToAny(v) ?? NSNull() }
        return out
    }
}
