// PracticeWords: what the Practice pane says about rules (ADR-0156, ADR-0158).
// Plain functions over plain values, so that the words are tested without a
// window and without the engine.

import Foundation

/// Where a rule works.
public enum PracticePlace: String, CaseIterable, Sendable {
    case deny, nudge, prompt, file

    /// The place as the user picks it.
    public var title: String {
        switch self {
        case .deny: return "Stop it"
        case .nudge: return "Remind at the moment"
        case .prompt: return "Tell the assistant (advice)"
        case .file: return "Write it into the project’s file (advice)"
        }
    }

    /// The one visible button of a row, short enough for a narrow pane.
    public var action: String {
        switch self {
        case .deny: return "Stop It"
        case .nudge: return "Remind"
        case .prompt: return "Advise"
        case .file: return "Write to File…"
        }
    }

    /// The same choice in a menu, beside other verbs.
    public var menuTitle: String {
        switch self {
        case .deny: return "Stop It"
        case .nudge: return "Remind at the Moment"
        case .prompt: return "Tell the Assistant (Advice)"
        case .file: return "Write It into the Project’s File…"
        }
    }

    /// One word for a list.
    public var word: String {
        switch self {
        case .deny: return "Stops"
        case .nudge: return "Reminds"
        case .prompt: return "Advice"
        case .file: return "In the file"
        }
    }

    /// What the choice is worth.
    public var explanation: String {
        switch self {
        case .deny: return "MARVIN refuses the step until the rule is met. The assistant cannot ignore this."
        case .nudge: return "MARVIN says it at the moment it matters. The assistant can ignore it."
        case .prompt: return "MARVIN says it once, at the start of a session. The assistant can ignore it."
        case .file: return "One line in AGENTS.md or CLAUDE.md, for team mates and other tools too. The assistant can ignore it."
        }
    }

    /// The word for a tier from the engine; an unknown one is shown as it is.
    public static func word(_ tier: String) -> String {
        PracticePlace(rawValue: tier)?.word ?? tier
    }

    /// The places a finding offers, the recommended one first.
    public static func offered(_ places: [String]?, recommended: String?) -> [PracticePlace] {
        let all = (places ?? []).compactMap(PracticePlace.init(rawValue:))
        guard let first = recommended.flatMap(PracticePlace.init(rawValue:)), all.contains(first) else { return all }
        return [first] + all.filter { $0 != first }
    }
}

/// When a button of the Practice pane waits: what makes a rule do more, or in
/// more places, is agreed to with its whole text on the screen
/// (docs/design/supervisor-screens.md, "The rule for a yes").
public enum PracticeConsent {
    /// By the id of the button. `tier`: what the rule is now.
    public static func widens(_ action: String, tier: String? = nil) -> Bool {
        if action.hasPrefix("place-") { return true }
        if action.hasPrefix("tier-") {
            let order = ["file", "prompt", "nudge", "deny"]
            guard let now = tier.flatMap(order.firstIndex(of:)), let then = order.firstIndex(of: String(action.dropFirst(5))) else { return true }
            return then > now
        }
        return ["reactivate", "on", "promote", "promote-menu", "escalate", "approve-global", "brake-always"].contains(action)
    }

    /// The engine's question before a change that weakens the review before a
    /// commit; the same call with the user's yes goes through. Nil: a refusal.
    public static func question(status: Int, body: Data) -> String? {
        guard status == 409, let json = (try? JSONSerialization.jsonObject(with: body)) as? [String: Any],
              json["needsConfirm"] as? Bool == true, let error = json["error"] as? String, !error.isEmpty else { return nil }
        return error
    }

    /// What “Make It Firmer” turns a rule into. Nil: nothing is firmer.
    public static func firmer(_ tier: String) -> String? {
        ["prompt": "nudge", "nudge": "deny"][tier]
    }

    /// What an accepted finding becomes. Nil when the engine did not send its text or how firm it is.
    public struct Offer: Equatable, Sendable {
        public let text: ActText
        public let tier: String
        public init?(text: String?, tier: String?) {
            guard let text, let tier, !tier.isEmpty, !text.allSatisfy(\.isWhitespace) else { return nil }
            self.text = ActText(text); self.tier = tier
        }
    }

    /// The request that turns a finding into a rule. `shown` is the rule's text as it stood on the screen: the
    /// engine refuses when the rule would get any other.
    public static func approval(projectId: String, id: String, tier: String?, global: Bool, shown: String, message: String? = nil) -> [String: Any] {
        var body: [String: Any] = ["projectId": projectId, "id": id, "action": "approve", "global": global, "ruleText": shown]
        if let tier { body["tier"] = tier }
        if let message { body["message"] = message }
        return body
    }

    public static let mostUnits = 1200

    /// A text of the user's as the engine keeps it; nil when there is none or
    /// the engine would cut it.
    public static func words(_ text: String) -> String? {
        let words = text.trimmingCharacters(in: .whitespacesAndNewlines)
        return words.isEmpty || words.utf16.count > mostUnits ? nil : words
    }

    public static let notSent = "The text of this rule was not sent with the finding, so it cannot be accepted yet. Update MARVIN, or let the model draft a text with “Draft the Message…”."
}

/// Which group of the Findings tab a finding stands in.
public enum PracticeGroup: Equatable, Sendable {
    /// It waits for a yes, a no, or a firmer rule.
    case decide
    /// A fact, or something a rule already takes care of.
    case know
    case below, decided

    public static func of(state: String, covered: Bool) -> PracticeGroup {
        switch state {
        case "observed": return .below
        case "active", "fixed", "confirmed", "dismissed": return .decided
        case "report": return .know
        default: return covered ? .know : .decide
        }
    }
}

/// How often something happened out of the times it was looked at. A percentage
/// needs enough of them to mean anything.
public enum PracticeShare {
    static let enough = 20

    public static func text(_ hits: Int, of all: Int, _ what: String) -> String {
        let counts = "\(hits) of \(all) \(what)"
        guard all >= enough else { return counts }
        let p = Double(hits) / Double(all) * 100
        return counts + String(format: p > 0 && p < 10 ? " (%.1f%%)" : " (%.0f%%)", p)
    }

    /// `rate` is the failures out of the failures and the times it went right.
    public static func judged(_ failures: Int, rate: Double) -> String? {
        guard failures > 0, rate > 0 else { return nil }
        return text(failures, of: max(failures, Int((Double(failures) / rate).rounded())), "times it could be judged")
    }

    /// The verdict on a rule or a fix.
    public static func since(_ what: String, hits: Int, of all: Int, before: (hits: Int, sessions: Int)?) -> String {
        let now = "Since the \(what): " + text(hits, of: all, all == 1 ? "session" : "sessions")
        guard let before, before.sessions > 0 else { return now }
        return now + ". Before: " + text(before.hits, of: before.sessions, before.sessions == 1 ? "session" : "sessions")
    }
}

/// A run of the look back, in plain words.
public enum PracticeRunWords {
    public static func title(_ trigger: String) -> String {
        switch trigger {
        case "schedule": return "Nightly run"
        case "backtest": return "Full recount"
        default: return "Started by you"
        }
    }

    public static func summary(read: Int, new: Int, proposed: Int) -> String {
        "\(count(read, "session")) read · \(new) new · \(proposed) for you to decide"
    }

    public static func detail(again: Int, counted: Int, open: Int, ms: Int) -> String {
        var parts = ["\(count(again, "earlier finding")) came up again. \(count(counted, "event")) counted in all."]
        if open > 0 { parts.append("\(count(open, "session")) \(open == 1 ? "was" : "were") still going and \(open == 1 ? "waits" : "wait") for the next run.") }
        parts.append("It took \(took(ms)).")
        return parts.joined(separator: " ")
    }

    static func took(_ ms: Int) -> String {
        if ms < 1000 { return "less than a second" }
        return ms < 120_000 ? count(ms / 1000, "second") : count(ms / 60_000, "minute")
    }

    private static func count(_ n: Int, _ what: String) -> String { "\(n) \(what)\(n == 1 ? "" : "s")" }

    /// The question before a reset.
    public static let reset = "This deletes every finding with its counts, what you dismissed and why, what you marked as solved, and the list of runs. It cannot be undone. Your rules stay. The next run reads the sessions of the last weeks again, and what you had dismissed can come back."
}

/// The three starts of a rule set.
public enum PracticeChoiceWords {
    public static func title(_ set: String) -> String {
        switch set {
        case "blank": return "No rules"
        case "template": return "MARVIN’s rules"
        default: return "Your own"
        }
    }

    public static func explanation(_ set: String) -> String {
        switch set {
        case "blank": return "The assistant works as it likes. Nothing is asked of its way of working."
        case "template": return "The rules MARVIN comes with: ask the code graph first, plan larger work, review before a commit, say when it is done."
        default: return "Start from no rules or from MARVIN’s, then add, change and switch off what you want."
        }
    }

    /// What the project works with now, in one line. The counts are of rules
    /// that are on.
    public static func status(_ set: String, own: Int, marvin: Int) -> String {
        switch set {
        // The title beside it says "No rules" already.
        case "blank": return "The assistant works as it likes"
        case "template": return "\(count(marvin, "rule")), as they are built"
        default: return own + marvin == 0 ? "No rule is on" : "Yours: \(own) · MARVIN’s: \(marvin)"
        }
    }

    /// A title in front of another sentence.
    public static func sentence(_ title: String) -> String {
        let text = title.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let end = text.last(where: { !"”’\"'".contains($0) }), !".!?…:".contains(end) else { return text }
        return text + "."
    }

    /// Shown beside every choice.
    public static let protection = "MARVIN’s protection is not in this list and is on in every choice: it asks before risky commands, guards secrets, keeps each tab in its own folder, and leaves merging and pushing to you."

    /// What a switch would do, as the lines of a confirmation.
    public static func switchLines(on: [String], off: [String], changed: [String], ownRules: Bool, own: Int) -> [String] {
        var out: [String] = []
        if !on.isEmpty { out.append("Goes on: " + count(on.count, "rule")) }
        if !off.isEmpty { out.append("Goes off: " + count(off.count, "rule")) }
        if !changed.isEmpty { out.append("Works differently: " + count(changed.count, "rule")) }
        if own > 0 {
            out.append(ownRules
                ? "Your \(count(own, "own rule")) \(own == 1 ? "works" : "work")."
                : "Your \(count(own, "own rule")) \(own == 1 ? "is" : "are") set aside and \(own == 1 ? "comes" : "come") back with “Your own”.")
        }
        if out.isEmpty { out.append("Nothing changes for the assistant.") }
        out.append("Stops and reminders change at once. What the assistant is told changes with the next session.")
        return out
    }

    static func count(_ n: Int, _ noun: String) -> String { "\(n) \(noun)\(n == 1 ? "" : "s")" }
}

/// What a rule does when it is not met.
public enum PracticeBrakeWords {
    /// `passes` says when a rule gives way that does not always stop.
    public static func text(brake: String?, passes: String) -> String {
        if brake == "always" {
            return "Always stops until the rule is met. When it cannot be met, for example because a skill is not installed, it lets the step pass and records it."
        }
        switch passes {
        case "once": return "Stops once in a turn, then lets it pass and records it."
        case "twice": return "Stops twice in a turn, then lets it pass and records it."
        case "session": return "Stops twice in a session, then lets it pass and records it."
        default: return ""
        }
    }

    /// The menu's words for letting a rule give way.
    public static func giveWay(passes: String) -> String {
        passes == "once" ? "Stop Once, Then Let It Pass" : "Stop Twice, Then Let It Pass"
    }

    /// Why “always stop” is not offered.
    public static let noAlways = "“Always stop” is not offered here: MARVIN could not see when the rule is met, and the turn would hang."

    /// `since`: the day the count began, when that is known.
    public static func tally(fired: Double, passed: Double, since: String? = nil) -> String {
        if fired < 1 { return "Has not acted yet" }
        let times = (fired == 1 ? "once" : "\(Int(fired)) times") + (since.map { " since \($0)" } ?? "")
        return passed < 1 ? "Acted \(times)" : "Acted \(times), let through \(Int(passed))"
    }

    /// In place of a count for a rule that MARVIN does not count.
    public static func notCounted(tier: String) -> String {
        tier == "prompt" ? "Advice, not counted" : "Reminder, not counted"
    }
}

/// The outcome of trying a rule on the last days.
public enum PracticeTryWords {
    public static func text(watched: Bool, fired: Int, sessions: Int, read: Int, inWindow: Int, days: Int, complete: Bool, estimate: Bool) -> String {
        guard watched else { return "Advice has no moment, so there is nothing to count." }
        var out = fired == 0
            ? "In the last \(days) days it would not have acted, in \(PracticeChoiceWords.count(read, "session"))."
            : "In the last \(days) days it would have acted \(fired == 1 ? "once" : "\(fired) times") in \(sessions) of \(PracticeChoiceWords.count(read, "session"))."
        if !complete { out += " Not every session was read (\(read) of \(inWindow))." }
        if estimate { out += " An estimate: the files of a commit are known only as far as commands name them." }
        return out
    }
}

/// The form for the user's own rule, and what it sends.
public struct PracticeRuleForm: Equatable, Sendable {
    public enum Moment: String, CaseIterable, Sendable {
        case edit, command, commit, tool, always

        public var title: String {
            switch self {
            case .edit: return "A file is edited"
            case .command: return "A command is run"
            case .commit: return "A commit is made"
            case .tool: return "A tool is used"
            case .always: return "No single moment"
            }
        }

        /// The instruction under the field, with an example.
        public var help: String {
            switch self {
            case .edit: return "Which files? For example: src/generated/**"
            case .command: return "Which command? For example: git push"
            case .commit: return "Only when it takes certain files? For example: db/migrations/**. Leave it empty for every commit."
            case .tool: return "Which tool? For example: WebFetch"
            case .always: return "MARVIN cannot check this one, so it can only be advice. A file, a command, a commit or a skill can be checked."
            }
        }
    }

    public var text = ""
    public var moment: Moment = .edit
    public var paths = ""
    public var command = ""
    public var tool = ""
    public var skills = ""
    public var place: PracticePlace?
    public var alwaysStop = true
    public var everyProject = false

    public init() {}

    static func list(_ raw: String) -> [String] {
        raw.split(whereSeparator: { $0 == "," || $0.isNewline })
            .map { $0.trimmingCharacters(in: .whitespaces) }
            .filter { !$0.isEmpty }
    }

    public var recommended: PracticePlace { moment == .always ? .prompt : .deny }
    public var chosen: PracticePlace {
        guard let place, places.contains(place) else { return recommended }
        return place
    }
    public var places: [PracticePlace] {
        moment == .always ? [.prompt, .file] : [.deny, .nudge, .prompt, .file]
    }
    /// A stop can only hold for ever when a skill can lift it.
    public var canAlwaysStop: Bool { chosen == .deny && !Self.list(skills).isEmpty }

    /// What the choice is worth. A stop that gives way does not say it holds.
    public var effect: String {
        guard chosen == .deny else { return chosen.explanation }
        let givesWay = "MARVIN refuses the step twice in a turn, then lets it pass and records it."
        guard canAlwaysStop else {
            return givesWay + " To always stop, name a skill above, so that MARVIN can see when the rule is met."
        }
        return alwaysStop ? chosen.explanation : givesWay
    }

    /// What is still missing, as the user reads it.
    public var missing: String? {
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Write the rule as a sentence." }
        switch moment {
        case .edit where Self.list(paths).isEmpty: return "Name at least one path."
        case .command where command.trimmingCharacters(in: .whitespaces).isEmpty: return "Name the command."
        case .tool where tool.trimmingCharacters(in: .whitespaces).isEmpty: return "Name the tool."
        default: return nil
        }
    }

    /// The `own` object of `POST /api/practice/rules` and `/try`.
    public var body: [String: Any] {
        var when: [String: Any] = ["on": moment.rawValue]
        switch moment {
        case .edit, .commit: when["paths"] = Self.list(paths)
        case .command: when["command"] = command
        case .tool: when["tool"] = tool
        case .always: break
        }
        var out: [String: Any] = [
            "text": text, "when": when, "tier": chosen.rawValue, "global": everyProject,
            "check": ["skills": moment == .always ? [] : Self.list(skills)],
        ]
        if chosen == .deny { out["brake"] = canAlwaysStop && alwaysStop ? "always" : "twice" }
        return out
    }
}

/// The one place where a file changes when a line goes in or out, with a little
/// of what stands around it.
public enum PracticeLineDiff {
    public enum Kind: Equatable, Sendable { case same, added, removed }
    public struct Row: Equatable, Sendable, Identifiable {
        public let id: Int
        public let kind: Kind
        public let text: String
    }

    public static func rows(before: String, after: String, around: Int = 2) -> [Row] {
        let a = lines(before), b = lines(after)
        guard a != b else { return [] }
        var head = 0
        while head < min(a.count, b.count), a[head] == b[head] { head += 1 }
        var tail = 0
        while tail < min(a.count, b.count) - head, a[a.count - 1 - tail] == b[b.count - 1 - tail] { tail += 1 }
        let parts: [(Kind, ArraySlice<String>)] = [
            (.same, a[max(0, head - around)..<head]),
            (.removed, a[head..<(a.count - tail)]),
            (.added, b[head..<(b.count - tail)]),
            (.same, a[(a.count - tail)..<min(a.count, a.count - tail + around)]),
        ]
        let lines = parts.flatMap { kind, texts in texts.map { (kind, $0) } }
        return lines.enumerated().map { Row(id: $0.offset, kind: $0.element.0, text: $0.element.1) }
    }

    /// The line break at the end of a file is not a line of its own.
    private static func lines(_ text: String) -> [String] {
        let all = text.components(separatedBy: "\n").map { $0.hasSuffix("\r") ? String($0.dropLast()) : $0 }
        return all.last == "" ? all.dropLast() : all
    }
}

/// The rules file is there and the engine cannot open or write it. Its reason is the system's text.
public enum PracticeRulesTrouble {
    public static let headline = "Your rules file cannot be used, so your own rules do not work now."

    public static func detail(_ reason: String) -> String {
        let plain = reason.replacingOccurrences(of: #"\s*\(os error \d+\)"#, with: "", options: .regularExpression)
            .trimmingCharacters(in: .whitespacesAndNewlines)
        let why = plain.lowercased().contains("permission denied") || plain.lowercased().contains("operation not permitted")
            ? "MARVIN is not allowed to open or change it." : plain.isEmpty ? "" : "The reason: \(plain)\(plain.hasSuffix(".") ? "" : ".")"
        return (why.isEmpty ? "" : why + " ") + "It is rules.json in the folder practice of MARVIN’s data folder. Until it can be used, no change of a rule is saved."
    }
}
