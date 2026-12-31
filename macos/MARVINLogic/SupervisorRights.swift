// SupervisorRights — what the user gave the supervisor, and what it did with it
// (ADR-0151; design in docs/design/supervisor-screens.md).
//
// The engine decides: it raises the card, judges what widens, and says why it
// refuses. What is decided here is only which button the app offers, so that
// narrowing never asks and widening always shows a card first. A wrong guess
// costs a refusal with its reason, never a right.

import Foundation

// MARK: - The emergency stop (`status.stop`)

/// Present only while everything is stopped. A stop the engine could not read
/// has no time and no author, and is still a stop.
public struct SupervisorStop: SupervisorReadable, Decodable, Equatable, Sendable {
    public let at: String?
    public let by: String?
    /// The work in the tabs the supervisor opened was ended too.
    public let tabs: Bool
    /// What the stop ended: "wake", "merge", "opener", "command".
    public let ended: [String]
    public let endedTabs: Int?
    /// What was told to end and has not yet.
    public let ending: [String]

    public init?(_ j: SupervisorJSON) {
        guard !j.isNull else { return nil }
        self.init(at: j["at"].words, by: j["by"].words, tabs: j["tabs"].flag ?? false,
                  ended: j["ended"]["running"].texts,
                  endedTabs: j["ended"]["tabs"].isNull ? nil : j["ended"]["tabs"].list.count,
                  ending: j["ending"].texts)
    }

    public init(at: String?, by: String?, tabs: Bool = false, ended: [String] = [], endedTabs: Int? = nil, ending: [String] = []) {
        self.at = at; self.by = by; self.tabs = tabs; self.ended = ended; self.endedTabs = endedTabs; self.ending = ending
    }

    /// "Stopped by you at 14:02".
    public func headline(now: Date = Date(), timeZone: TimeZone = .current) -> String {
        guard let at, SessionLedger.parseISO(at) != nil else { return "Everything is stopped" }
        return "Stopped by \(SupervisorLabels.person(by)) at \(SupervisorDates.moment(at, now: now, timeZone: timeZone))"
    }

    /// What was ended and what still ends, in one sentence each.
    public var lines: [String] {
        var out: [String] = []
        var gone = ended.filter { !ending.contains($0) }.map(Self.part)
        if let n = endedTabs, n > 0 { gone.append("the work of \(n) tab\(n == 1 ? "" : "s")") }
        out.append(gone.isEmpty ? "Nothing was running." : "Ended: \(gone.joined(separator: ", ")).")
        if !ending.isEmpty { out.append("Still ending: \(ending.map(Self.part).joined(separator: ", ")).") }
        out.append("Nothing starts until you release it, also after a restart.")
        return out
    }

    private static func part(_ code: String) -> String {
        switch code {
        case "wake": return "its own work"
        case "merge": return "the merge"
        case "opener": return "opening tabs"
        case "command": return "commands"
        default: return SupervisorLabels.readable(code).lowercased()
        }
    }

    /// What Stop Everything does; the button's help and the command's subtitle.
    public static let promise = "Ends its work, a merge, opening tabs and commands at once. Nothing starts again until you release it. Tabs go on with their work, also those it opened; Also Stop Its Tabs ends that."
    /// What the question before a release says.
    public static let releaseQuestion = "What waited goes on: its wakes, the queue, merges and commands that are due. Rights and limits stay as they are."
}

/// `status.newTabs`: what it may do in a tab from the tab's first message on.
public struct SupervisorNewTabs: SupervisorReadable, Decodable, Equatable, Sendable {
    public let level: String
    public init?(_ j: SupervisorJSON) {
        guard let level = j["level"].words else { return nil }
        self.init(level: level)
    }
    public init(level: String) { self.level = level }

    /// Narrowest first. `answer-confirms` is never a default: it is given to one tab.
    public static let levels = ["off", "observe", "answer-questions"]

    /// Raising the level is a right, so it asks; lowering does not.
    public static func widens(from old: String?, to new: String) -> Bool {
        (levels.firstIndex(of: new) ?? levels.count) > (levels.firstIndex(of: old ?? "off") ?? 0)
    }

    public static func consequence(_ level: String) -> String {
        switch level {
        case "off": return "A new tab is yours alone until you say otherwise in it."
        case "observe": return "It sees what new tabs do and may tell you about it. It does not write in them."
        case "answer-questions": return "It may answer questions and write in new tabs, as far as its own switches and mandates go."
        default: return "This level is not known to this version of the app."
        }
    }
}

// MARK: - Mandates (`GET /api/supervisor/mandates`)

public struct SupervisorMandate: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let category: String
    public let label: String
    public let on: Bool
    /// `opened` | `watched` | `all`.
    public let tabs: String
    public let perDay: Int
    public let rules: [String]
    public let expiresAt: String?
    /// The other program this is for; nil is the supervisor.
    public let program: String?
    /// For `open`: it writes the briefs of new tabs itself.
    public let ownWords: Bool
    /// `active` | `expired` | `withdrawn` | `refused`.
    public let state: String
    /// Why it counts for nothing.
    public let why: String?
    /// What it allows, in the engine's words.
    public let text: [String]

    public init?(_ j: SupervisorJSON) {
        guard let id = j["id"].words, let category = j["category"].words else { return nil }
        self.init(id: id, category: category, label: j["label"].words, on: j["mode"].text == "on",
                  tabs: j["tabs"].words ?? "watched", perDay: j["perDay"].whole ?? 0, rules: j["rules"].texts,
                  expiresAt: j["expiresAt"].words, program: j["program"].words, ownWords: j["ownWords"].flag == true,
                  state: j["state"].words ?? (j["withdrawn"].flag == true ? "withdrawn" : "active"),
                  why: j["why"].words, text: j["text"].texts)
    }

    public init(id: String, category: String, label: String? = nil, on: Bool, tabs: String = "watched", perDay: Int,
                rules: [String] = [], expiresAt: String?, program: String? = nil, ownWords: Bool = false, state: String = "active",
                why: String? = nil, text: [String] = []) {
        self.id = id; self.category = category; self.label = label ?? SupervisorLabels.category(category)
        self.on = on; self.tabs = tabs; self.perDay = perDay; self.rules = rules; self.expiresAt = expiresAt
        self.program = program; self.ownWords = ownWords; self.state = state; self.why = why; self.text = text
    }

    public var isActive: Bool { state == "active" }

    /// "On · 12 a day · tabs it watches · until 28 Jan".
    public func line(now: Date = Date(), timeZone: TimeZone = .current) -> String {
        switch state {
        case "refused": return "No longer counts\(why.map { ": \($0)" } ?? "")"
        case "withdrawn": return "Withdrawn"
        case "expired": return "Ended"
        default: break
        }
        var parts = [on ? "On" : "In shadow", "\(perDay) a day"]
        if program == nil, category != "open" { parts.append(SupervisorLabels.tabs(tabs)) }
        if ownWords { parts.append("in its own words") }
        parts.append(SupervisorDates.until(expiresAt, now: now, timeZone: timeZone))
        return parts.joined(separator: " · ")
    }
}

public struct SupervisorMandateCategory: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let label: String
    public let what: String
    /// The level a tab needs for it.
    public let needs: String
    /// How often it said what it would do.
    public let would: Int
    public let paired: Int
    public let agreed: Int
    public let covered: Int
    public let notCovered: Int
    /// Why acts were left to the user, most frequent first as the engine sends them.
    public let misses: [Miss]

    public struct Miss: Equatable, Sendable {
        public let code: String
        public let what: String
        public let count: Int
        public init(code: String, what: String, count: Int) { self.code = code; self.what = what; self.count = count }
    }

    public init?(_ j: SupervisorJSON) {
        guard let id = j["id"].words else { return nil }
        let s = j["stats"]
        self.init(id: id, label: j["label"].words, what: j["what"].text ?? "", needs: j["needs"].words ?? "answer-questions",
                  would: s["would"].whole ?? 0, paired: s["paired"].whole ?? 0, agreed: s["agreed"].whole ?? 0,
                  covered: s["covered"].whole ?? 0, notCovered: s["notCovered"].whole ?? 0,
                  misses: s["reasons"].list.compactMap { r in
                      r["code"].words.map { Miss(code: $0, what: r["what"].text ?? "", count: r["count"].whole ?? 1) }
                  })
    }

    public init(id: String, label: String? = nil, what: String = "", needs: String = "answer-questions", would: Int = 0,
                paired: Int = 0, agreed: Int = 0, covered: Int = 0, notCovered: Int = 0, misses: [Miss] = []) {
        self.id = id; self.label = label ?? SupervisorLabels.category(id); self.what = what; self.needs = needs
        self.would = would; self.paired = paired; self.agreed = agreed; self.covered = covered
        self.notCovered = notCovered; self.misses = misses
    }

    /// Enough answers of the user's own to judge by, and nearly all the same as its own.
    public var isProven: Bool { paired >= 20 && Double(agreed) >= 0.9 * Double(paired) }

    /// "Would have done the same as you 19 of 20 times."
    public var agreementLine: String? {
        guard would + paired > 0 else { return nil }
        guard paired > 0 else { return "Said \(would) time\(would == 1 ? "" : "s") what it would do. Nothing of yours to compare with yet." }
        return "Would have done the same as you \(agreed) of \(paired) times."
    }
}

public struct SupervisorMandates: SupervisorReadable, Equatable, Sendable {
    public let mandates: [SupervisorMandate]
    public let categories: [SupervisorMandateCategory]
    /// Categories that can be given to another program.
    public let forPrograms: [String]
    public let maxDays: Int
    public let maxPerDay: Int

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(mandates: SupervisorMandate.list(j["mandates"]), categories: SupervisorMandateCategory.list(j["categories"]),
                  forPrograms: j["forPrograms"].texts, maxDays: j["maxDays"].whole ?? 90, maxPerDay: j["maxPerDay"].whole ?? 200)
    }

    public init(mandates: [SupervisorMandate] = [], categories: [SupervisorMandateCategory] = [], forPrograms: [String] = [],
                maxDays: Int = 90, maxPerDay: Int = 200) {
        self.mandates = mandates; self.categories = categories; self.forPrograms = forPrograms
        self.maxDays = maxDays; self.maxPerDay = maxPerDay
    }

    /// What needs a look first, then what stands, in the engine's order of categories.
    public var forSupervisor: [SupervisorMandate] { sorted { $0.program == nil } }
    public var programs: [SupervisorMandate] { sorted { $0.program != nil } }

    private func sorted(_ mine: (SupervisorMandate) -> Bool) -> [SupervisorMandate] {
        let order = Dictionary(categories.enumerated().map { ($1.id, $0) }, uniquingKeysWith: { a, _ in a })
        return mandates.filter { mine($0) && ($0.isActive || $0.state == "refused") }.sorted {
            if $0.isActive != $1.isActive { return !$0.isActive }
            return (order[$0.category] ?? .max, $0.id) < (order[$1.category] ?? .max, $1.id)
        }
    }

    public func category(_ id: String) -> SupervisorMandateCategory? { categories.first { $0.id == id } }

    /// The mandate a new one for this category would take the place of.
    public func standing(_ category: String, program: Bool) -> SupervisorMandate? {
        mandates.last { $0.category == category && $0.isActive && ($0.program != nil) == program }
    }

    /// The one suggestion a user without any mandate sees.
    public var suggestion: SupervisorMandateCategory? {
        guard forSupervisor.isEmpty else { return nil }
        return category("questions") ?? categories.first
    }
}

/// What the sheet holds while the user fills it in.
public struct SupervisorMandateDraft: Equatable, Sendable {
    public enum Change: Equatable, Sendable { case none, narrower, wider }

    public var category: String
    public var on: Bool
    public var tabs: String
    public var perDay: Int
    public var expiresAt: Date
    /// "" is the supervisor itself.
    public var program: String
    /// "Opens tasks in its own words": off unless the user ticks it, and only for `open`.
    public var ownWords = false

    /// Safe values for a first try: in shadow, the tabs it watches, 20 a day, 30 days.
    public init(category: String, view: SupervisorMandates, program: String = "", now: Date = Date()) {
        self.category = category; self.program = program
        on = !program.isEmpty
        tabs = program.isEmpty ? "watched" : "all"
        perDay = min(20, view.maxPerDay)
        expiresAt = now.addingTimeInterval(Double(min(30, view.maxDays)) * 86_400)
    }

    public init(_ m: SupervisorMandate, now: Date = Date()) {
        category = m.category; on = m.on; tabs = m.tabs; perDay = m.perDay; program = m.program ?? ""
        expiresAt = m.expiresAt.flatMap(SessionLedger.parseISO) ?? now
        ownWords = m.ownWords
    }

    /// Fewer tabs, fewer a day, an earlier end or back to shadow is narrower.
    /// One thing that widens makes the whole change one for a card.
    public func change(from m: SupervisorMandate) -> Change {
        guard m.isActive, m.category == category, (m.program ?? "") == program else { return .wider }
        let end = m.expiresAt.flatMap(SessionLedger.parseISO) ?? .distantPast
        let reach = ["opened": 0, "watched": 1, "all": 2]
        let steps = [(on ? 1 : 0) - (m.on ? 1 : 0), (reach[tabs] ?? 3) - (reach[m.tabs] ?? 3), perDay - m.perDay,
                     Int(expiresAt.timeIntervalSince(end).rounded()), (ownWords ? 1 : 0) - (m.ownWords ? 1 : 0)]
        if steps.contains(where: { $0 > 0 }) { return .wider }
        return steps.allSatisfy { $0 == 0 } ? .none : .narrower
    }

    /// Why this cannot be asked for, in words, or nil.
    public func problem(_ view: SupervisorMandates, now: Date = Date()) -> String? {
        if perDay < 1 || perDay > view.maxPerDay { return "A day takes 1 to \(view.maxPerDay)." }
        if expiresAt <= now { return "The end must be in the future." }
        if expiresAt > now.addingTimeInterval(Double(view.maxDays) * 86_400) { return "A mandate ends after \(view.maxDays) days at the latest." }
        if program.count > 60 { return "The name has 60 characters at most." }
        return nil
    }

    /// The end of a day the user picked, never past what the engine takes.
    public static func end(of day: Date, view: SupervisorMandates, now: Date = Date(), calendar: Calendar = .current) -> Date {
        let start = calendar.startOfDay(for: day)
        let end = (calendar.date(byAdding: .day, value: 1, to: start) ?? start).addingTimeInterval(-60)
        return min(end, now.addingTimeInterval(Double(view.maxDays) * 86_400 - 60))
    }

    /// Raises the card; it gives nothing.
    public func proposeBody(projectId: String) -> [String: Any] {
        var body: [String: Any] = ["projectId": projectId, "action": "propose", "category": category,
                                   "mode": on ? "on" : "shadow", "tabs": tabs, "perDay": perDay,
                                   "expiresAt": SupervisorDates.iso(expiresAt)]
        // The confirms category names which cards it covers; there is one such rule.
        if category == "confirms" { body["rules"] = ["gated"] }
        if !program.isEmpty { body["program"] = program }
        if category == "open", ownWords { body["ownWords"] = true }
        return body
    }

    /// Only what changed: a value sent again would have to match to the millisecond.
    public func narrowBody(projectId: String, from m: SupervisorMandate) -> [String: Any] {
        var body: [String: Any] = ["projectId": projectId, "action": "narrow", "id": m.id]
        if on != m.on { body["mode"] = on ? "on" : "shadow" }
        if tabs != m.tabs { body["tabs"] = tabs }
        if perDay != m.perDay { body["perDay"] = perDay }
        if ownWords != m.ownWords { body["ownWords"] = ownWords }
        let end = m.expiresAt.flatMap(SessionLedger.parseISO) ?? .distantPast
        if Int(expiresAt.timeIntervalSince(end).rounded()) != 0 { body["expiresAt"] = SupervisorDates.iso(expiresAt) }
        return body
    }

    public static func withdrawBody(projectId: String, id: String) -> [String: Any] {
        ["projectId": projectId, "action": "withdraw", "id": id]
    }
}

// MARK: - Allow once (`GET /api/supervisor/grants`)

public struct SupervisorGrant: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let sessionId: String?
    public let act: SupervisorAct
    public let expiresAt: String?
    /// `waiting` | `used` | `withdrawn` | `expired` | `refused`.
    public let state: String
    public let endedAt: String?
    public let why: String?
    /// The engine knows it of a closed tab too.
    public let tabTitle: String?

    public init?(_ j: SupervisorJSON) {
        guard let id = j["id"].words else { return nil }
        self.init(id: id, sessionId: j["marvinSessionId"].words, act: SupervisorAct(j["rawAct"]) ?? SupervisorAct(summary: "An act this version cannot show"),
                  expiresAt: j["expiresAt"].words, state: j["state"].words ?? "waiting", endedAt: j["endedAt"].words, why: j["why"].words, tabTitle: j["tabTitle"].words)
    }

    public init(id: String, sessionId: String?, act: SupervisorAct, expiresAt: String?, state: String = "waiting",
                endedAt: String? = nil, why: String? = nil, tabTitle: String? = nil) {
        self.id = id; self.sessionId = sessionId; self.act = act; self.expiresAt = expiresAt
        self.state = state; self.endedAt = endedAt; self.why = why; self.tabTitle = tabTitle
    }

    public func line(now: Date = Date(), timeZone: TimeZone = .current) -> String {
        switch state {
        case "waiting": return "Not used yet · \(SupervisorDates.until(expiresAt, now: now, timeZone: timeZone))"
        case "used": return "Used\(endedAt.map { " \(SupervisorDates.moment($0, now: now, timeZone: timeZone))" } ?? "")"
        case "withdrawn": return "Withdrawn"
        case "expired": return "Ended, not used"
        case "refused": return "No longer counts\(why.map { ": \($0)" } ?? "")"
        default: return SupervisorLabels.readable(state)
        }
    }
}

public struct SupervisorGrants: SupervisorReadable, Equatable, Sendable {
    public let grants: [SupervisorGrant]
    public let error: String?
    public let maxHours: Int

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(grants: SupervisorGrant.list(j["grants"]), error: j["error"].words, maxHours: j["maxHours"].whole ?? 24)
    }

    public init(grants: [SupervisorGrant] = [], error: String? = nil, maxHours: Int = 24) {
        self.grants = grants; self.error = error; self.maxHours = maxHours
    }

    /// What may still be used, then what no longer counts. What is over is in Decided for you.
    public var open: [SupervisorGrant] {
        grants.filter { $0.state == "waiting" } + grants.filter { $0.state == "refused" }
    }

    /// The engine takes a command only when it starts in the tab's own folder.
    public static func command(_ typed: String, folder: String?) -> String {
        let text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let folder, !text.isEmpty, !text.hasPrefix("cd \(quoted(folder)) && "), !text.hasPrefix("cd \(folder) && ") else { return text }
        return "cd \(quoted(folder)) && \(text)"
    }

    private static func quoted(_ path: String) -> String {
        let plain = path.unicodeScalars.allSatisfy { CharacterSet.alphanumerics.contains($0) || "/._-".unicodeScalars.contains($0) }
        return plain ? path : "'" + path.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    public static func proposeBody(projectId: String, sessionId: String, command: String, expiresAt: Date) -> [String: Any] {
        ["projectId": projectId, "action": "propose", "marvinSessionId": sessionId, "toolName": "Bash",
         "input": ["command": command], "expiresAt": SupervisorDates.iso(expiresAt)]
    }

    public static func withdrawBody(projectId: String, id: String) -> [String: Any] {
        ["projectId": projectId, "action": "withdraw", "id": id]
    }
}

// MARK: - An act in full

/// A raw act as the engine built it: what a user reads before allowing it, and
/// what was allowed.
public struct SupervisorAct: SupervisorReadable, Equatable, Sendable {
    public let summary: String
    public let toolName: String?
    public let input: SupervisorJSON

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(summary: j["summary"].words ?? j["toolName"].words ?? "An act", toolName: j["toolName"].words, input: j["input"])
    }

    public init(summary: String, toolName: String? = nil, input: SupervisorJSON = .null) {
        self.summary = summary; self.toolName = toolName; self.input = input
    }

    public init(_ raw: SupervisorInboxItem.RawAct) {
        self.init(summary: raw.summary, toolName: raw.toolName, input: raw.input ?? .null)
    }

    /// The exact act: a command as it stands, everything else field by field.
    public var full: String {
        // The log keeps only the start of a very long one.
        if let start = input["cut"].words, input.fields.count == 1 { return start + "\n… The log kept only this much." }
        if let command = input["command"].words, input.fields.keys.allSatisfy({ $0 == "command" || $0 == "description" }) { return command }
        return input.isNull ? summary : input.prettyText
    }

    /// A shell command is read as it stands, never in words about it.
    public var isCommand: Bool { toolName == "Bash" || (toolName == nil && !input["command"].isNull) }

    /// Any other act in words, made from its own fields. `title` names a tab by its id; `tab` is the one it was
    /// done in, for an act that does not say. The engine's summary stands for an act that is not in the list.
    public func words(tab: String? = nil, title: (String) -> String?) -> String {
        if isCommand { return full }
        let id = input["marvinSessionId"].words ?? tab
        let name = id.flatMap(title).map { "the tab “\($0)”" } ?? "a tab"
        switch toolName ?? "" {
        case "close_session" where !input.isNull:
            switch input["worktree"].words {
            case "merge": return "Close \(name) and merge its branch into the current branch"
            case "discard": return "Close \(name), and delete its folder and its branch"
            case nil, "keep": return "Close \(name) and keep its branch"
            // Another way than this version knows: the engine's own words, below.
            default: break
            }
        case "cancel": return "Stop what runs in \(name)"
        case "approve_plan": return "Approve the plan of \(name) and let it start"
        case "send":
            if let text = input["message"].words { return "Send to \(name): \(text)" }
        case "post_notice":
            if let text = input["text"].words { return "Tell every open tab: \(text)" }
        case "set_posture":
            let set = input["posture"].fields.sorted { $0.key < $1.key }
            if !set.isEmpty { return "Change \(name): " + set.map { "\(Self.setting($0.key)) to \(Self.value($0.value))" }.joined(separator: ", ") }
        case "new_session", "investigate":
            if let first = input["firstMessage"].words {
                return "Open \(input["title"].words.map { "the new tab “\($0)”" } ?? "a new tab") in a folder of its own. It starts with: \(first)"
            }
        case "propose_queue":
            let entries = input["entries"].list
            if !entries.isEmpty {
                return "Open \(entries.count == 1 ? "a tab" : "\(entries.count) tabs, one after another"), each in a folder of its own: "
                    + entries.map { "“\($0["title"].words ?? "no title")”" }.joined(separator: ", ")
            }
        case "answer":
            let said = ["answers", "other"].flatMap { input[$0].fields.sorted { $0.key < $1.key } }
            if !said.isEmpty { return "Answer: " + said.map { "\($0.key) → \(Self.value($0.value))" }.joined(separator: "; ") }
        case "Edit", "MultiEdit", "NotebookEdit":
            if let path = input["file_path"].words ?? input["notebook_path"].words { return "Change the file \(path)" }
        case "Write":
            if let path = input["file_path"].words { return "Write the file \(path)" }
        default:
            break
        }
        // The engine answers with the bare name for a tool it has no sentence for. A tool that only borrowed a name
        // of MARVIN's is told in the summary, so no name is put in its place here.
        if let tool = toolName, summary == tool { return SupervisorLabels.verb(tool) }
        return id.map { summary.replacingOccurrences(of: "tab \($0)", with: name) } ?? summary
    }

    private static func setting(_ key: String) -> String {
        key == "permissionStrategy" ? "permissions" : SupervisorLabels.readable(key).lowercased()
    }

    private static func value(_ v: SupervisorJSON) -> String {
        v.text ?? (v.list.isEmpty ? v.prettyText : v.list.map { value($0) }.joined(separator: ", "))
    }
}

// MARK: - Decided for you (`GET /api/supervisor/decided`)

public struct SupervisorDecision: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let at: String
    /// `supervisor` | `external`; an unknown author is shown as another program, never as the user.
    public let by: String
    public let sessionId: String?
    /// The engine knows it of a closed tab too.
    public let tabTitle: String?
    public let verb: String
    public let label: String
    public let mandateId: String?
    public let grantId: String?
    public let reason: String?
    public let grounds: [String]
    public let act: SupervisorAct?
    /// `done` | `failed` | `unknown`.
    public let outcome: String
    public let undoneAt: String?
    public let undo: Undo

    public enum Undo: Equatable, Sendable {
        case possible(String)
        case impossible(String)
    }

    public init?(_ j: SupervisorJSON) {
        guard let id = j["id"].words, let at = j["at"].words else { return nil }
        let u = j["undo"]
        self.init(id: id, at: at, by: j["by"].words ?? "supervisor", sessionId: j["tab"].words, tabTitle: j["tabTitle"].words, verb: j["verb"].words ?? "",
                  label: j["label"].words ?? SupervisorLabels.category(j["category"].text ?? ""),
                  mandateId: j["mandateId"].words, grantId: j["grantId"].words,
                  reason: j["reason"].words,
                  grounds: j["grounds"].list.compactMap { $0["label"].words ?? $0["excerpt"].words ?? $0["ref"].words },
                  act: SupervisorAct(j["rawAct"]), outcome: j["outcome"].words ?? "unknown", undoneAt: j["undoneAt"].words,
                  undo: u["possible"].flag == true ? .possible(u["what"].text ?? "") : .impossible(u["why"].text ?? ""))
    }

    public init(id: String, at: String, by: String = "supervisor", sessionId: String? = nil, tabTitle: String? = nil, verb: String = "", label: String,
                mandateId: String? = nil, grantId: String? = nil, reason: String? = nil, grounds: [String] = [],
                act: SupervisorAct? = nil, outcome: String = "done", undoneAt: String? = nil, undo: Undo) {
        self.id = id; self.at = at; self.by = by; self.sessionId = sessionId; self.tabTitle = tabTitle; self.verb = verb; self.label = label
        self.mandateId = mandateId; self.grantId = grantId; self.reason = reason; self.grounds = grounds; self.act = act
        self.outcome = outcome; self.undoneAt = undoneAt; self.undo = undo
    }

    public var isExternal: Bool { by != "supervisor" }
    /// One line: the act in words, or a command's first line.
    public func headline(_ title: (String) -> String?) -> String {
        guard let act else { return SupervisorLabels.verb(verb) }
        return act.isCommand ? act.summary : act.words(tab: sessionId, title: { self.title($0, title) })
    }

    /// A tab's title: the engine's for its own tab, which may be closed, else what the app knows.
    public func title(_ id: String, _ known: (String) -> String?) -> String? {
        (id == sessionId ? tabTitle : nil) ?? known(id)
    }

    /// Nil when it simply was done.
    public var outcomeLabel: String? {
        if undoneAt != nil { return "Undone" }
        switch outcome {
        case "done": return nil
        case "failed": return "Failed"
        default: return "Not known if it happened"
        }
    }

    public static func undoBody(projectId: String, id: String) -> [String: Any] {
        ["projectId": projectId, "action": "undo", "id": id]
    }

    public static func readAll(_ data: Data) -> [SupervisorDecision]? {
        guard let j = SupervisorJSON.parse(data), case .object = j else { return nil }
        return list(j["decided"])
    }

    /// One group a day, newest first, as the engine sends them.
    public static func days(_ all: [SupervisorDecision], now: Date = Date(), timeZone: TimeZone = .current) -> [(title: String, acts: [SupervisorDecision])] {
        var out: [(title: String, acts: [SupervisorDecision])] = []
        for d in all {
            let title = SupervisorDates.heading(d.at, now: now, timeZone: timeZone)
            if out.last?.title == title { out[out.count - 1].acts.append(d) } else { out.append((title, [d])) }
        }
        return out
    }
}

// MARK: - The check of these decisions (`/api/audit` with `target: "supervisor"`: POST makes one, GET has the last)

public struct SupervisorAudit: SupervisorReadable, Equatable, Sendable {
    public struct Finding: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let title: String
        public let severity: String
        public let claim: String
        public let evidence: String
        public let suggest: String?
        /// The lines of the log it is about; none when it is about no single act.
        public let ledgerIds: [String]
        public var id: String { title + evidence }

        public init?(_ j: SupervisorJSON) {
            guard let title = j["title"].words else { return nil }
            self.init(title: title, severity: j["severity"].words ?? "", claim: j["claim"].text ?? "",
                      evidence: j["evidence"].text ?? "", suggest: j["suggest"].words, ledgerIds: j["ledgerIds"].texts)
        }
        public init(title: String, severity: String = "", claim: String = "", evidence: String = "", suggest: String? = nil, ledgerIds: [String] = []) {
            self.title = title; self.severity = severity; self.claim = claim; self.evidence = evidence; self.suggest = suggest
            self.ledgerIds = ledgerIds
        }
    }

    public let findings: [Finding]
    public let costUsd: Double?
    public let path: String?
    /// When it was, for the one the engine keeps.
    public let at: String?

    public init?(_ j: SupervisorJSON) {
        guard j["ok"].flag == true else { return nil }
        self.init(findings: Finding.list(j["findings"]), costUsd: j["costUsd"].number, path: j["path"].words)
    }
    public init(findings: [Finding], costUsd: Double? = nil, path: String? = nil, at: String? = nil) {
        self.findings = findings; self.costUsd = costUsd; self.path = path; self.at = at
    }

    /// The answer of GET: `{last}`, null before the first check.
    public static func last(_ data: Data) -> SupervisorAudit? {
        guard let last = SupervisorJSON.parse(data)?["last"], case .object = last else { return nil }
        return SupervisorAudit(findings: Finding.list(last["findings"]), costUsd: last["costUsd"].number, at: last["at"].words)
    }

    public func findings(about d: SupervisorDecision) -> [Finding] { findings.filter { $0.ledgerIds.contains(d.id) } }

    /// Findings about none of the acts on screen.
    public func others(_ shown: [SupervisorDecision]) -> [Finding] {
        findings.filter { f in !shown.contains { f.ledgerIds.contains($0.id) } }
    }

    public func summary(now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let cost = costUsd.map { String(format: " · cost $%.2f", $0) } ?? ""
        let when = at.map { " \(SupervisorDates.heading($0, now: now, timeZone: timeZone).lowercasedStart) \(SupervisorDates.clock($0, timeZone: timeZone))" } ?? ""
        let found = findings.isEmpty ? "nothing found" : "\(findings.count) finding\(findings.count == 1 ? "" : "s")"
        return "Checked\(when): \(found)\(cost)"
    }
}

// MARK: - What holds for every right

public enum SupervisorLimits {
    /// The engine enforces it; every place that gives a right says it (ADR-0151).
    public static let staysYours = "Always yours: production, deploys, the main line, release tags, deleting data, throwing work away, money, contracts, credentials, switching a check off, and its own rights and limits."
}

/// The four switches from before mandates: what it does without one, because
/// something of the user's already settles it.
public enum SupervisorSwitch {
    public static func title(_ category: String) -> String {
        switch category {
        case "questions": return "Answer questions"
        case "nudges": return "Remind tabs"
        case "posture": return "Tighten tab settings"
        case "confirms": return "Answer permission cards"
        default: return SupervisorLabels.readable(category)
        }
    }
    public static func what(_ category: String) -> String {
        switch category {
        case "questions": return "It answers a tab's question when the tab's plan or a file already does. Anything else still comes to you."
        case "nudges": return "It writes to a tab that stopped before its plan was finished, and may stop a turn that runs in circles."
        case "posture": return "It may give a tab stricter settings. It can never loosen them."
        case "confirms": return "It answers ordinary permission cards in the tabs you set to “Answer confirms”. Protected files, merging and pushing stay with you."
        default: return "This switch is not known to this version of the app."
        }
    }
}
