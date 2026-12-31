// SupervisorCards — what the cards of the supervisor's rights say (ADR-0151,
// ADR-0152, ADR-0155; docs/design/supervisor-screens.md).
//
// A card is the only place where the user says yes, so nothing of an act may be
// left out unseen: a field or a sentence this version does not know is shown as
// it came, and a long act keeps its consent back until it was opened. What is
// changed is only how it reads: a time, a level or a tab's id in words.

import Foundation

/// One named part of an act: "The exact command", then the command.
public struct SupervisorActPart: Equatable, Sendable, Identifiable {
    public let title: String
    public let text: String
    /// Set in the code face: it counts letter by letter.
    public let isCode: Bool
    /// What an edit takes out of a file, and what it puts in.
    public enum Change: Equatable, Sendable { case out, `in` }
    public let change: Change?
    public var id: String { title }
    public init(_ title: String, _ text: String, isCode: Bool = false, change: Change? = nil) {
        self.title = title; self.text = text; self.isCode = isCode; self.change = change
    }
}

/// One term of what is given, and what stands there now when that is another.
public struct SupervisorFact: Equatable, Sendable, Identifiable {
    public let title: String
    public let text: String
    public let before: String?
    /// Wider than what asked for it.
    public let widens: Bool
    /// Paths: they need the whole width.
    public let isCode: Bool
    public var id: String { title }
    public init(_ title: String, _ text: String, before: String? = nil, widens: Bool = false, isCode: Bool = false) {
        self.title = title; self.text = text; self.before = before; self.widens = widens; self.isCode = isCode
    }
}

public enum SupervisorCards {
    /// A card the newer kinds draw: every queue card without a view of its own, and a plan.
    public static func isRight(_ i: SupervisorInboxItem) -> Bool {
        if i.kind == "queue", let kind = i.queue?.kind { return !["entries", "guard", "hold", "merge"].contains(kind) }
        return isPlan(i)
    }

    public static func isPlan(_ i: SupervisorInboxItem) -> Bool { i.rawAct?.toolName == "approve_plan" }

    /// It tells the user something and asks for nothing.
    public static func onlyTells(_ i: SupervisorInboxItem) -> Bool { !i.actions.contains { $0.role != "dismiss" } }

    public static func title(_ i: SupervisorInboxItem) -> String {
        if i.kind == "new-tab" { return i.rawAct?.toolName == "investigate" ? "Start an investigation?" : "Open a tab?" }
        switch i.queue?.kind {
        case "mandate" where i.queue?.terms["program"].words != nil: return "Let another program decide?"
        case "": return i.escalatedBecause.label
        case let kind: return SupervisorLabels.card(kind: i.kind, queueKind: kind, act: i.rawAct?.toolName, text: i.queue?.text ?? []) ?? i.escalatedBecause.label
        }
    }

    public static func symbol(_ i: SupervisorInboxItem) -> String {
        switch i.queue?.kind {
        case "mandate": return "checkmark.shield"
        case "mandate-refused", "merge-refused", "guard-refused": return "xmark.shield"
        case "grant": return "1.circle"
        case "command", "command-refused": return "terminal"
        case "program": return "memorychip"
        case nil where isPlan(i): return "list.bullet.clipboard"
        default: return "questionmark.circle"
        }
    }

    /// Who asked, in one sentence; nil on a card that only tells something.
    public static func asked(_ i: SupervisorInboxItem) -> String? {
        if onlyTells(i) { return nil }
        if isPlan(i) { return i.tabTitle.map { "From the tab “\($0)”." } }
        switch i.queue?.kind {
        case "mandate", "grant", "command": return i.queue?.askedBy == "supervisor" ? "The supervisor asks for this." : "You asked for this."
        default: return i.queue?.askedBy.map { "Asked for by \(SupervisorLabels.person($0))." }
        }
    }

    /// The supervisor's own words for asking, when it wrote any.
    public static func itsReason(_ i: SupervisorInboxItem) -> String? {
        guard let text = i.recommendation?.text.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty else { return nil }
        if i.queue != nil, i.queue?.askedBy != "supervisor" { return nil }
        return text == "The supervisor asks for this." ? nil : text
    }

    // MARK: Sentences of the engine

    /// A time as the app writes it, a level by its name, a tab by its title. Never used on an act.
    public static func plain(_ line: String, now: Date = Date(), timeZone: TimeZone = .current, tab: (String) -> String? = { _ in nil }) -> String {
        var out = replace(#"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2}(\.\d+)?)?(Z|[+-]\d{2}:\d{2})"#, in: ActText.visible(line)) {
            let words = SupervisorDates.moment($0, now: now, timeZone: timeZone)
            return words.isEmpty ? $0 : words
        }
        out = replace(#"\bby the user\b(?!['’])"#, in: out) { _ in "by you" }
        for level in SupervisorDelegation.allCases {
            out = out.replacingOccurrences(of: "\"\(level.rawValue)\"", with: "“\(level.title)”")
        }
        return replace(#"\btab [0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}"#, in: out) { tab(String($0.dropFirst(4))).map { "the tab “\($0)”" } ?? "a tab" }
    }

    private static func replace(_ pattern: String, in text: String, _ with: (String) -> String) -> String {
        var out = "", rest = text[...]
        while let r = rest.range(of: pattern, options: .regularExpression) {
            out += rest[..<r.lowerBound] + with(String(rest[r]))
            rest = rest[r.upperBound...]
        }
        return out + rest
    }

    // MARK: The act

    /// The act field by field, in the order it is read. A field without a name of its own keeps its words, and nothing is left out.
    public static func parts(_ act: SupervisorInboxItem.RawAct, tab: (String) -> String? = { _ in nil }) -> [SupervisorActPart] {
        guard let input = act.input, case .object(var fields) = input, !fields.isEmpty else {
            return [SupervisorActPart("What it does", act.input.flatMap(\.text) ?? act.summary)]
        }
        if let id = fields["marvinSessionId"]?.text { fields["marvinSessionId"] = .string(tab(id) ?? unknownTab) }
        let known = names.compactMap { n in fields[n.key].map { (n, $0) } }
        let other = fields.keys.filter { key in !names.contains { $0.key == key } }.sorted()
        return known.compactMap { n, v in part(n.title, v, code: n.code, change: n.change) }
            + other.compactMap { part(SupervisorLabels.readable($0), fields[$0]!, code: false) }
    }

    /// A merge in lines anybody can read: what goes in, and into what. Nil when the act holds anything they would not
    /// say; then its fields are shown one by one. The act as it was sent stays beside them, folded.
    public static func merge(_ act: SupervisorInboxItem.RawAct, _ preview: SupervisorInboxItem.Preview?) -> [SupervisorActPart]? {
        guard ["worktrees.merge", "worktrees.merge-all"].contains(act.toolName), let input = act.input, Set(input.fields.keys) == ["slugs", "seen"],
              case .array(let slugs) = input["slugs"], slugs.allSatisfy({ $0.text != nil }) else { return nil }
        let seen = input["seen"], branches = seen["branches"].fields, asked = Set(slugs.compactMap(\.text))
        guard Set(seen.fields.keys) == ["target", "head", "branches"], let target = seen["target"].words, let head = seen["head"].words,
              !branches.isEmpty, asked == Set(branches.keys) || (asked.isEmpty && act.toolName == "worktrees.merge-all") else { return nil }
        var lines: [String] = []
        for (_, b) in branches.sorted(by: { $0.key < $1.key }) {
            guard Set(b.fields.keys) == ["branch", "tip"], let name = b["branch"].words, let tip = b["tip"].words else { return nil }
            var line = "\(name) at \(tip.prefix(10))"
            if let brings = preview?.branches?.first(where: { $0.branch == name }) {
                line += ": \(count(brings.commits, "commit")), \(count(brings.filesChanged, "file")) changed"
            }
            lines.append(line)
        }
        return [.init(lines.count == 1 ? "This branch" : "These branches", lines.joined(separator: "\n"), isCode: true),
                .init("Goes into", "\(target) at \(head.prefix(10))", isCode: true)]
    }

    private static func count(_ n: Int, _ what: String) -> String { "\(n) \(what)\(n == 1 ? "" : "s")" }

    /// What git says of the merge before it is made.
    public static func ahead(_ p: SupervisorInboxItem.Preview) -> String {
        let lines = "+\(p.added) −\(p.removed) lines"
        switch p.verdict {
        case "clean": return "No conflicts · \(lines)"
        case "behind": return "No conflicts · \(count(p.behind ?? 0, "commit")) behind · \(lines)"
        case "conflict": return "Conflicts in " + p.conflictFiles.joined(separator: ", ")
        default: return "Git could not say yet whether it merges cleanly"
        }
    }

    /// For a tab nobody can name: its id would tell the user nothing.
    public static let unknownTab = "Its title is not known"

    private static let names: [(key: String, title: String, code: Bool, change: SupervisorActPart.Change?)] = [
        ("file_path", "File", true, nil), ("notebook_path", "File", true, nil), ("path", "File", true, nil),
        ("command", "The exact command", true, nil), ("old_string", "Takes out", true, .out), ("new_string", "Puts in", true, .in),
        ("replace_all", "In every place it stands", false, nil), ("content", "The whole new text", true, .in), ("new_source", "The new text", true, .in),
        ("plan", "The plan", false, nil), ("message", "The message", false, nil), ("firstMessage", "The first message", false, nil),
        ("question", "The question", false, nil),
        ("title", "Title", false, nil), ("description", "What the tab says it is", false, nil), ("marvinSessionId", "Tab", false, nil),
        ("run_in_background", "Goes on in the background", false, nil), ("timeout", "Time limit (ms)", false, nil),
    ]

    private static func part(_ title: String, _ v: SupervisorJSON, code: Bool, change: SupervisorActPart.Change? = nil) -> SupervisorActPart? {
        switch v {
        case .null: return nil
        case .bool(let b): return .init(title, b ? "Yes" : "No")
        case .string(let s): return .init(title, s.isEmpty ? "Nothing" : s, isCode: code, change: change)
        case .array(let a) where !a.isEmpty && a.allSatisfy({ $0.text != nil }): return .init(title, v.texts.joined(separator: "\n"), isCode: code)
        case .number: return .init(title, v.prettyText)
        default: return .init(title, v.prettyText, isCode: true)
        }
    }

    /// The call a permission card asks for, whoever draws it: every field of it. `name` is the tool in words.
    public static func parts(tool: String, input: SupervisorJSON, name: String) -> [SupervisorActPart] {
        let all = parts(.init(toolName: tool, input: input, summary: name))
        guard tool == "ExitPlanMode", input["plan"].words == nil else { return all }
        return [SupervisorActPart("The plan", "MARVIN sent no plan text. Keep planning and ask it to write the plan out.")] + all.filter { !["The plan", "What it does"].contains($0.title) }
    }

    /// Acts whose sentence (`SupervisorAct.words`) says all of them, and the fields it says. Any other act, and one
    /// with a field more, shows its fields beside it.
    public static func isSaidInWords(_ act: SupervisorInboxItem.RawAct) -> Bool {
        guard let said = saidInWords[act.toolName], let fields = act.input?.fields else { return saidInWords[act.toolName] != nil }
        if act.toolName == "close_session", let how = fields["worktree"]?.text, !["keep", "merge", "discard"].contains(how) { return false }
        return fields.allSatisfy { said.contains($0.key) || $0.value.isNull }
    }

    private static let saidInWords: [String: Set<String>] = [
        "close_session": ["marvinSessionId", "worktree"], "cancel": ["marvinSessionId"], "send": ["marvinSessionId", "message", "kind"],
        "post_notice": ["text"], "set_posture": ["marvinSessionId", "posture"], "answer": ["answers", "other"],
        "new_session": ["title", "firstMessage", "tree"], "investigate": ["title", "firstMessage", "tree"], "worktrees.merge": ["slugs"],
    ]

    /// How much of the act its short form leaves out, and what to do then.
    public static func leftOut(_ act: SupervisorInboxItem.RawAct) -> String? {
        guard let n = act.notShown else { return nil }
        let characters = "\(n.characters) character\(n.characters == 1 ? "" : "s")"
        let lines = n.lines == 0 ? "" : "\(n.lines) line\(n.lines == 1 ? "" : "s"), "
        return "Its short form leaves out \(lines)\(characters). Open all of it before you say yes."
    }

    /// The engine sent the short form alone, and it is not the whole act: there is nothing to open, so nobody can say yes.
    public static func hidesAct(_ i: SupervisorInboxItem) -> Bool {
        guard let act = i.rawAct, act.notShown != nil else { return false }
        return act.input == nil || act.input == .null
    }

    // MARK: The supervisor's words

    /// What the supervisor says to it. Where it wrote nothing the engine repeats its reason, which stands on the card already.
    public static func advice(_ i: SupervisorInboxItem) -> String {
        func bare(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines.union(["."])).lowercased() }
        guard let text = i.recommendation?.text, bare(text) != bare(i.escalatedBecause.label) else { return "" }
        return text
    }

    /// What it would have answered in a tab, once the user asked to see it.
    public struct Proposal: Equatable, Sendable {
        public let line: String
        /// Its free text, whole, by question.
        public let own: [SupervisorActPart]
    }

    public static func proposal(_ p: SupervisorProposalWire) -> Proposal {
        if ["allow", "deny"].contains(p.actionId) { return Proposal(line: "Supervisor would \(p.actionId) it", own: []) }
        var own = (p.other?.fields ?? [:]).sorted { $0.key < $1.key }.map { SupervisorActPart($0.key, $0.value.text ?? $0.value.prettyText) }
        if own.isEmpty, let other = p.other, !other.isNull, other != .object([:]) { own = [SupervisorActPart("Its own words", other.prettyText)] }
        // `answer` ends with the same text, cut: without it the options are left.
        func options(_ answer: String) -> String {
            for text in own.map({ $0.text.trimmingCharacters(in: .whitespacesAndNewlines) }) {
                func isText(_ s: Substring) -> Bool { s == text || (answer.utf16.count >= SupervisorProposalWire.answerCut && !s.isEmpty && text.hasPrefix(s)) }
                if isText(answer[...]) { return "" }
                if let comma = answer.indices.first(where: { answer[$0] == "," && isText(answer[answer.index(after: $0)...]) }) { return String(answer[..<comma]) }
            }
            return answer
        }
        let said = (p.answer ?? []).map(options).filter { !$0.isEmpty }.joined(separator: ", ")
        return Proposal(line: "Supervisor would answer" + (!said.isEmpty ? " " + said : own.isEmpty ? "" : " in its own words"), own: own)
    }

    // MARK: A question

    /// One question, and the answer the click sends to it.
    public struct Answer: Equatable, Sendable {
        public let question: String
        public let chosen: [SupervisorInboxItem.Question.Option]
        /// Free text of the supervisor's, sent beside the options.
        public let other: String?
        /// The options it leaves.
        public let others: Int
    }

    /// The answer is the engine's own; an option is only looked up for what it says about itself. Without an answer nothing is marked.
    public static func answers(_ i: SupervisorInboxItem) -> [Answer] {
        let asked = i.question?.questions ?? []
        // The click sends every answer, so one to a question that is not on the card is shown too.
        let more = Set([i.recommendation?.answer, i.recommendation?.other].flatMap { $0.map { Array($0.fields.keys) } ?? [] })
            .subtracting(asked.map(\.question)).sorted().map { SupervisorInboxItem.Question(question: $0, options: []) }
        return (asked + more).map { q in
            let sent = i.recommendation?.answer?[q.question] ?? .null
            let labels = sent.text.map { [$0] } ?? sent.texts
            return Answer(question: q.question, chosen: labels.map { label in
                let same = q.options.filter { $0.label == label }
                return same.count == 1 ? same[0] : .init(label: label)
            }, other: i.recommendation?.other?[q.question].words, others: q.options.filter { !labels.contains($0.label) }.count)
        }
    }

    /// Whether there is an answer to agree to for each question.
    public static func showsEveryAnswer(_ i: SupervisorInboxItem) -> Bool {
        let all = answers(i)
        return !all.isEmpty && all.allSatisfy { !$0.chosen.isEmpty || $0.other != nil }
    }

    // MARK: A mandate

    /// "On · 12 a day · tabs it watches · until 28 Jan", for what a card would give or end.
    public static func mandateLine(_ terms: SupervisorJSON, now: Date = Date(), timeZone: TimeZone = .current) -> String? {
        // A proposal has no id yet, and what it replaces is told as it stood.
        var fields = terms.fields
        fields["id"] = .string("-")
        fields["state"] = .string("active")
        return SupervisorMandate(.object(fields))?.line(now: now, timeZone: timeZone)
    }

    // MARK: A named command

    /// The terms of a command, each with what stands now where that differs.
    public static func facts(_ c: SupervisorCommand, replacing old: SupervisorCommand? = nil) -> [SupervisorFact] {
        func all(_ c: SupervisorCommand) -> [(String, String)] {
            var out = [("Folder", c.folder == "." ? "The project's main folder" : c.folder), ("Who starts it", starters(c))]
            if !c.times.isEmpty || !c.events.isEmpty { out.append(("If it cannot then", c.lateOnce ? "Starts once, later" : "Left out")) }
            out += [("Ends after", duration(c.limitSeconds)), ("A day", "\(c.perDay) time\(c.perDay == 1 ? "" : "s") at most"),
                    ("Two at once", c.overlap ? "Yes" : "No")]
            out.append((c.afterCommit ? "Files taken from the last commit" : "Only while unchanged", c.pins.isEmpty ? "No file is checked" : c.pins.joined(separator: "\n")))
            return out
        }
        let before = old.map { Dictionary(all($0), uniquingKeysWith: { a, _ in a }) }
        return all(c).map { title, text in
            SupervisorFact(title, text, before: before.flatMap { b in (b[title] ?? "Nothing") == text ? nil : b[title] ?? "Nothing" },
                           isCode: !c.pins.isEmpty && text == c.pins.joined(separator: "\n"))
        }
    }

    private static func starters(_ c: SupervisorCommand) -> String {
        let events = c.events.map(SupervisorCommand.event).map { $0.prefix(1).uppercased() + $0.dropFirst() }
        return ((c.bySupervisor ? ["You", "The supervisor"] : ["Only you"]) + c.times.map(\.words) + events).joined(separator: "\n")
    }

    static func duration(_ seconds: Int) -> String {
        if seconds < 60 { return "\(seconds) s" }
        let h = seconds / 3_600, m = seconds % 3_600 / 60, s = seconds % 60
        return [h > 0 ? "\(h) h" : nil, m > 0 ? "\(m) min" : nil, s > 0 ? "\(s) s" : nil].compactMap { $0 }.joined(separator: " ")
    }

    /// The engine's sentences that the facts say already, apart from those only it can say. One it adds later is never folded away.
    public static func split(command text: [String]) -> (told: [String], more: [String]) {
        let told = text.filter { line in inFacts.contains { line.hasPrefix($0) } }
        return (told, text.filter { !told.contains($0) })
    }

    private static let inFacts = [
        "It runs exactly the text above", "It is ended after ", "Only your own click starts it", "The supervisor may start it whenever",
        "The supervisor may not start it", "At most ", "MARVIN starts it by itself", "If it cannot start within ",
        "Only while these files ", "It gets no key ",
    ]

    // MARK: A new tab

    public static func facts(_ t: SupervisorInboxItem.NewTab) -> [SupervisorFact] {
        let wider = Set(t.wider ?? []), p = t.posture
        var out: [SupervisorFact] = []
        if t.tree?.mode == "shared" { out.append(.init("Works in", "Your main folder, shared")) }
        else { out.append(.init("Works in", "A new copy" + (t.tree?.baseRef.map { " of \($0)" } ?? "") + (t.tree?.baseSha.map { " at \($0.prefix(7))" } ?? ""))) }
        out.append(.init("Permissions", p?.strategy.map(strategy) ?? "This card does not say", widens: wider.contains("permissionStrategy")))
        if let m = p?.mode { out.append(.init("Mode", SupervisorLabels.readable(m), widens: wider.contains("mode"))) }
        if let m = p?.modelLabel ?? p?.model { out.append(.init("Model", m, widens: wider.contains("model"))) }
        if let e = p?.effort { out.append(.init("Effort", SupervisorEffortPicker.title(forKey: e), widens: wider.contains("thinkingMode"))) }
        out.append(.init("The supervisor", level(t.delegation)))
        if let until = t.follow { out.append(.init("It follows it", until == "merge-ready" ? "Until it can be merged" : until == "scope-met" ? "Until its work is done" : SupervisorLabels.readable(until))) }
        // Something wider that has no row of its own is still said.
        let shown = ["permissionStrategy", "mode", "model", "thinkingMode"]
        for w in wider.subtracting(shown).sorted() { out.append(.init(SupervisorLabels.readable(w), "Wider than your latest tab", widens: true)) }
        return out
    }

    /// An engine that could not compare the settings with the user's tabs says why; "nothing wider" would be a guess.
    public static func notCompared(_ t: SupervisorInboxItem.NewTab) -> String? {
        guard let why = t.notCompared else { return nil }
        let reason = why.trimmingCharacters(in: .whitespacesAndNewlines)
        return "Whether its settings are wider than your tabs' is not known." + (reason.isEmpty ? "" : " " + reason + (reason.hasSuffix(".") ? "" : "."))
    }

    public static func strategy(_ code: String) -> String {
        guard let s = PermissionStrategyChoice(rawValue: code) else { return SupervisorLabels.readable(code) }
        switch s {
        case .gated: return "Asks first"
        case .auto: return "Approves by itself"
        case .full: return "Full auto"
        }
    }

    /// What it may do in the tab.
    static func level(_ code: String?) -> String {
        guard let code else { return "This card does not say" }
        switch SupervisorDelegation(rawValue: code) {
        case .off: return "Does not see it"
        case .observe: return "Only watches"
        case .answerQuestions: return "Answers its questions"
        case .answerConfirms: return "Answers questions and permissions"
        case nil: return SupervisorLabels.readable(code)
        }
    }

    /// Who can ask for a tab, by `requestedBy.kind`.
    public static let askers = [
        "user-message": "You asked for this", "supervisor": "The supervisor asks for this", "backlog": "MARVIN would start it for a backlog item",
    ]

    public static func askedForTab(_ t: SupervisorInboxItem.NewTab, now: Date = Date(), timeZone: TimeZone = .current) -> String? {
        guard let by = t.requestedBy else { return nil }
        let at = SupervisorDates.moment(by.at, now: now, timeZone: timeZone)
        let who = askers[by.kind] ?? "Asked for by \(SupervisorLabels.readable(by.kind).lowercased())"
        return who + (at.isEmpty ? "." : ", \(at).")
    }

    // MARK: What to do next

    public enum Next: Equatable, Sendable {
        case rights, commands, merge, queue, limits, tab(String)
    }

    /// The one step a card offers that asks for nothing itself.
    public static func next(_ i: SupervisorInboxItem) -> Next? {
        switch i.queue?.kind {
        case "mandate-refused": return .rights
        case "command-refused": return .commands
        case "merge-refused": return .merge
        case "guard-refused": return .queue
        case "program":
            // The engine ends such programs, or it still runs and its tab is where to stop it.
            if let tab = i.sessionId, i.queue?.text.contains(where: { $0.contains("still runs") }) == true { return .tab(tab) }
            return .limits
        default: return nil
        }
    }

    /// A widened setting on a card that changes a tab: "Permissions".
    public static func setting(_ key: String) -> String {
        switch key {
        case "permissionStrategy": return "Permissions"
        case "thinkingMode": return "Effort"
        default: return SupervisorLabels.readable(key)
        }
    }
    public static func value(_ key: String, _ v: SupervisorJSON?) -> String {
        guard let v, !v.isNull else { return "not known" }
        guard let code = v.text else { return part("", v, code: false)?.text ?? "" }
        switch key {
        case "permissionStrategy": return strategy(code)
        case "thinkingMode": return SupervisorEffortPicker.title(forKey: code)
        case "model": return code
        default: return SupervisorLabels.readable(code)
        }
    }
}
