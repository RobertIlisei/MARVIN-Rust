// AskForm — the questions of `AskUserQuestion` as the question sheet shows them.
//
// Nothing that was asked is dropped: a question or an option that cannot be
// read stands on the sheet as it came. A pick is an option's id, so two options
// with the same words are still two.

import Foundation

public struct AskOption: Identifiable, Equatable, Sendable {
    /// From its position, not minted: the sheet reads the form on every
    /// keystroke in the "Other" field, and a fresh id would make every row a
    /// new one each time (audit C25).
    public let id: String
    public let label: String
    public let description: String
    public let preview: String?
    /// Fields this version does not know.
    public let unread: [SupervisorActPart]
}

public struct AskQuestion: Identifiable, Equatable, Sendable {
    public let id: String
    public let question: String
    public let header: String
    public let multiSelect: Bool
    public let options: [AskOption]
    public let unread: [SupervisorActPart]
}

public struct AskForm: Equatable, Sendable {
    public let questions: [AskQuestion]
    /// What could not be read, as it came.
    public let unread: [SupervisorActPart]

    public init(_ input: SupervisorJSON) {
        var questions: [AskQuestion] = []
        var unread = SupervisorShape.object(SupervisorShape.keys("questions", "answers", "annotations", "metadata")).unread(in: input)
        for (qi, q) in input["questions"].list.enumerated() {
            var options: [AskOption] = []
            for (oi, o) in q["options"].list.enumerated() {
                guard let label = o["label"].text else {
                    unread.append(SupervisorActPart("Question \(qi + 1), option \(oi + 1)", o.prettyText, isCode: true))
                    continue
                }
                options.append(AskOption(id: "\(qi).\(oi)", label: label, description: o["description"].text ?? "", preview: o["preview"].text,
                                         unread: SupervisorShape.object(SupervisorShape.keys("label", "description", "preview")).unread(in: o)))
            }
            guard let text = q["question"].text, !options.isEmpty else {
                unread.append(SupervisorActPart("Question \(qi + 1)", q.prettyText, isCode: true))
                continue
            }
            questions.append(AskQuestion(id: "\(qi)", question: text, header: q["header"].text ?? "Choose", multiSelect: q["multiSelect"].flag ?? false, options: options,
                                         unread: SupervisorShape.object(SupervisorShape.keys("question", "header", "multiSelect", "options")).unread(in: q)))
        }
        self.questions = questions
        self.unread = unread
    }

    /// Every question needs a pick or words of the user's own. Both are kept by the question's id.
    public func isAnswered(picked: [String: Set<String>], other: [String: String]) -> Bool {
        questions.allSatisfy { !(picked[$0.id] ?? []).isEmpty || !Self.words(other[$0.id]).isEmpty }
    }

    /// The answers as the tool takes them: the question's text, and the labels
    /// joined with commas (SDK convention).
    public func answers(picked: [String: Set<String>], other: [String: String]) -> [String: String] {
        var out: [String: String] = [:]
        for q in questions {
            let labels = q.options.filter { picked[q.id]?.contains($0.id) ?? false }.map(\.label)
            out[q.question] = (labels + [Self.words(other[q.id])].filter { !$0.isEmpty }).joined(separator: ",")
        }
        return out
    }

    private static func words(_ s: String?) -> String { (s ?? "").trimmingCharacters(in: .whitespaces) }
}
