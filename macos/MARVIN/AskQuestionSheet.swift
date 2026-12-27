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

import SwiftUI

// MARK: - Parsed question model

struct AskOption: Identifiable, Equatable {
    /// Derived from position and label, not minted: the sheet re-parses on every
    /// keystroke in the "Other" field, and fresh `UUID`s made every row a new
    /// identity each time (audit C25).
    let id: String
    let label: String
    let description: String
    let preview: String?
}

struct AskQuestion: Identifiable, Equatable {
    let id: String
    let question: String
    let header: String
    let multiSelect: Bool
    let options: [AskOption]

    /// Parse the `AskUserQuestion` tool input (ChatJSON) into typed questions.
    /// Tolerant — a malformed entry is skipped rather than crashing the sheet.
    static func parse(_ input: ChatJSON?) -> [AskQuestion] {
        guard case let .object(root)? = input,
              case let .array(rawQuestions)? = root["questions"] else { return [] }
        return rawQuestions.enumerated().compactMap { qi, q in
            guard case let .object(qo) = q,
                  case let .string(question)? = qo["question"],
                  case let .array(rawOpts)? = qo["options"] else { return nil }
            let header: String = {
                if case let .string(h)? = qo["header"] { return h }
                return "Choose"
            }()
            let multi: Bool = {
                if case let .bool(b)? = qo["multiSelect"] { return b }
                return false
            }()
            let opts: [AskOption] = rawOpts.enumerated().compactMap { oi, o in
                guard case let .object(oo) = o,
                      case let .string(label)? = oo["label"] else { return nil }
                let desc: String = { if case let .string(d)? = oo["description"] { return d }; return "" }()
                let preview: String? = { if case let .string(p)? = oo["preview"] { return p }; return nil }()
                return AskOption(id: "\(qi).\(oi)", label: label, description: desc, preview: preview)
            }
            guard !opts.isEmpty else { return nil }
            return AskQuestion(id: "\(qi)", question: question, header: header, multiSelect: multi, options: opts)
        }
    }
}

// MARK: - Sheet

@MainActor struct AskQuestionSheet: View {
    let request: ConfirmRequest
    /// Allow with the AskUserQuestionOutput `updatedInput`.
    let onSubmit: ([String: Any]) -> Void
    /// Deny — "you decide", proceed on MARVIN's recommendation.
    let onSkip: () -> Void

    /// qIndex → chosen option labels (a Set so multi-select is natural; a
    /// single-select question just holds 0 or 1).
    @State private var picked: [Int: Set<String>] = [:]
    /// qIndex → free-text for the auto-added "Other" choice.
    @State private var otherText: [Int: String] = [:]

    private var questions: [AskQuestion] { AskQuestion.parse(request.input) }

    private func isChosen(_ q: Int, _ label: String) -> Bool { picked[q]?.contains(label) ?? false }
    private func otherChosen(_ q: Int) -> Bool { !(otherText[q]?.trimmingCharacters(in: .whitespaces).isEmpty ?? true) }

    /// Every question must have an answer (a picked option or Other text).
    private var canSubmit: Bool {
        questions.indices.allSatisfy { i in !(picked[i]?.isEmpty ?? true) || otherChosen(i) }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header
            MarvinDivider()
            ScrollView {
                VStack(alignment: .leading, spacing: MarvinSpace.xl) {
                    ForEach(Array(questions.enumerated()), id: \.offset) { qi, q in
                        questionBlock(qi, q)
                    }
                    if questions.isEmpty {
                        Text("MARVIN asked a question, but its options couldn't be read. Skip to let it proceed.")
                            .font(MarvinFont.label)
                            .foregroundStyle(MarvinTheme.textMuted)
                    }
                }
                .padding(MarvinSpace.sheet)
            }
            MarvinDivider()
            footer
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
    private func questionBlock(_ qi: Int, _ q: AskQuestion) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Text(q.header)
                    .font(MarvinFont.detail.weight(.semibold))
                    .foregroundStyle(MarvinTheme.textMuted)
                if q.multiSelect {
                    Text("· choose any number")
                        .font(MarvinFont.detail)
                        .foregroundStyle(MarvinTheme.textMuted)
                }
            }
            Text(q.question)
                .font(MarvinFont.headline)
                .fixedSize(horizontal: false, vertical: true)
            ForEach(q.options) { opt in
                optionRow(qi, q, opt)
            }
            otherRow(qi, q)
        }
        // The options are the answer to this question: group them under it so
        // VoiceOver reads "<question>, group" before the first choice (C5).
        .accessibilityElement(children: .contain)
        .accessibilityLabel(q.question)
    }

    private func optionRow(_ qi: Int, _ q: AskQuestion, _ opt: AskOption) -> some View {
        let chosen = isChosen(qi, opt.label)
        return Button {
            toggle(qi, q, opt.label)
        } label: {
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: selectionIcon(multi: q.multiSelect, on: chosen))
                    .foregroundStyle(chosen ? Color.accentColor : MarvinTheme.textMuted)
                    .font(.system(size: 13))
                VStack(alignment: .leading, spacing: 2) {
                    Text(opt.label)
                        .font(MarvinFont.label.weight(.medium))
                        .foregroundStyle(MarvinTheme.textPrimary)
                    if !opt.description.isEmpty {
                        Text(opt.description)
                            .font(MarvinFont.detail)
                            .foregroundStyle(MarvinTheme.textMuted)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    if let preview = opt.preview, !preview.isEmpty {
                        Text(preview)
                            .font(MarvinFont.codeSmall)
                            .foregroundStyle(MarvinTheme.textMuted)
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
    private func otherRow(_ qi: Int, _ q: AskQuestion) -> some View {
        HStack(alignment: .top, spacing: 8) {
            Image(systemName: otherChosen(qi) ? "largecircle.fill.circle" : "circle")
                .foregroundStyle(otherChosen(qi) ? Color.accentColor : MarvinTheme.textMuted)
                .font(.system(size: 13))
                .padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text("Other")
                    .font(MarvinFont.label.weight(.medium))
                TextField("Type your own answer…", text: Binding(
                    get: { otherText[qi] ?? "" },
                    set: { newValue in
                        otherText[qi] = newValue
                        // Typing in Other clears single-select picks so the two
                        // don't both submit; multi-select keeps its picks.
                        if !q.multiSelect, !newValue.trimmingCharacters(in: .whitespaces).isEmpty {
                            picked[qi] = []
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

    private var footer: some View {
        MarvinSheetFooter(leading: {
            Button("Skip — You Decide") { onSkip() }
                .help("Let MARVIN proceed using its own recommended option.")
        }, actions: {
            // ⌘⏎, not bare Return: the "Other" field owns Return.
            Button("Send Choice") { submit() }
                .keyboardShortcut(.return, modifiers: [.command])
                .buttonStyle(.borderedProminent)
                .disabled(!canSubmit)
                .help("Send your choice (⌘⏎)")
        })
        .padding(MarvinSpace.l)
    }

    // MARK: - Selection logic

    private func selectionIcon(multi: Bool, on: Bool) -> String {
        if multi { return on ? "checkmark.square.fill" : "square" }
        return on ? "largecircle.fill.circle" : "circle"
    }

    private func toggle(_ qi: Int, _ q: AskQuestion, _ label: String) {
        var set = picked[qi] ?? []
        if q.multiSelect {
            if set.contains(label) { set.remove(label) } else { set.insert(label) }
        } else {
            set = [label]
            otherText[qi] = ""  // single-select option supersedes Other
        }
        picked[qi] = set
    }

    // MARK: - Submit → AskUserQuestionOutput

    private func submit() {
        var answers: [String: Any] = [:]
        for (qi, q) in questions.enumerated() {
            var parts = q.options.map(\.label).filter { picked[qi]?.contains($0) ?? false }
            let other = otherText[qi]?.trimmingCharacters(in: .whitespaces) ?? ""
            if !other.isEmpty { parts.append(other) }
            // AskUserQuestionOutput keys answers by the full question text;
            // multi-select joins labels with commas (SDK convention).
            answers[q.question] = parts.joined(separator: ",")
        }
        // Echo the original questions back alongside the answers — the SDK
        // builds the tool result (AskUserQuestionOutput) from updatedInput.
        var updated: [String: Any] = ["answers": answers]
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
