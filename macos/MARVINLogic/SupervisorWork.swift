// SupervisorWork — what the Work pages read: commands, the backlog pull, first
// messages, notes and the places for tabs (ADR-0139, ADR-0151, ADR-0152).
//
// Values and rules only; docs/design/supervisor-screens.md says which page
// shows what. The engine decides who may do what and says why it refuses.

import Foundation

// MARK: - Schedules (commands and the daily report share the shape)

/// "Every 30 min", or a time of day on some days of the week (1 is Monday).
public enum SupervisorSchedule: SupervisorReadable, Equatable, Hashable, Sendable {
    case every(minutes: Int)
    case at(String, days: [Int])

    public init?(_ j: SupervisorJSON) {
        if let n = j["every"].whole { self = .every(minutes: n); return }
        guard let at = j["at"].words else { return nil }
        self = .at(at, days: j["days"].list.compactMap(\.whole))
    }

    /// "Every 30 min" · "Every 2 h" · "Daily at 08:00" · "Mon–Fri at 08:00" · "Mon, Thu at 08:00".
    public var words: String {
        switch self {
        case .every(let n): return n % 60 == 0 ? "Every \(n == 60 ? "hour" : "\(n / 60) h")" : "Every \(n) min"
        case .at(let clock, let days): return "\(Self.dayWords(days)) at \(clock)"
        }
    }

    /// The same after other words: the name of a day keeps its capital.
    public var inSentence: String {
        let w = words
        return ["Every", "Daily"].contains { w.hasPrefix($0) } ? w.prefix(1).lowercased() + w.dropFirst() : w
    }

    public static let dayNames = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]

    static func dayWords(_ days: [Int]) -> String {
        let set = Set(days).filter { (1...7).contains($0) }.sorted()
        if set.isEmpty || set.count == 7 { return "Daily" }
        if set == [1, 2, 3, 4, 5] { return "Mon–Fri" }
        if set == [6, 7] { return "Sat and Sun" }
        return set.map { dayNames[$0 - 1] }.joined(separator: ", ")
    }

    public var body: [String: Any] {
        switch self {
        case .every(let n): return ["every": n]
        case .at(let clock, let days):
            let set = Set(days).filter { (1...7).contains($0) }.sorted()
            return set.isEmpty || set.count == 7 ? ["at": clock] : ["at": clock, "days": set]
        }
    }

    /// "8:5" → nil, "08:05" → itself. The engine takes two digits each.
    public static func clock(_ typed: String) -> String? {
        let p = typed.trimmingCharacters(in: .whitespaces).split(separator: ":", omittingEmptySubsequences: false)
        guard p.count == 2, let h = Int(p[0]), let m = Int(p[1]), (1...2).contains(p[0].count), p[1].count == 2,
              (0...23).contains(h), (0...59).contains(m) else { return nil }
        return String(format: "%02d:%02d", h, m)
    }
}

// MARK: - Named commands (`GET /api/supervisor/commands`)

public struct SupervisorCommand: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    /// The exact text that runs.
    public let command: String
    public let folder: String
    public let limitSeconds: Int
    public let bySupervisor: Bool
    public let times: [SupervisorSchedule]
    public let events: [String]
    /// A late start still counts: `once`; else it is left out.
    public let lateOnce: Bool
    public let perDay: Int
    public let overlap: Bool
    public let afterCommit: Bool
    public let onlyYou: Bool
    /// Files whose content was fixed with the approval.
    public let pins: [String]
    /// `active` | `changed` | `refused`.
    public let state: String
    public let why: String?
    public let last: SupervisorCommandRun?

    /// Reads a command of the list and, without an id, the proposal of a card.
    public init?(_ j: SupervisorJSON) {
        guard let name = j["name"].words, let command = j["command"].text else { return nil }
        self.init(id: j["id"].words ?? name, name: name, command: command, folder: j["folder"].words ?? ".",
                  limitSeconds: j["limitSeconds"].whole ?? 0, bySupervisor: j["startedBy"].texts.contains("supervisor"),
                  times: SupervisorSchedule.list(j["times"]), events: j["events"].texts, lateOnce: j["late"].text == "once",
                  perDay: j["perDay"].whole ?? 0, overlap: j["overlap"].flag ?? false, afterCommit: j["afterCommit"].flag ?? false,
                  onlyYou: j["onlyYou"].flag ?? false, pins: j["pins"].fields.keys.sorted(), state: j["state"].words ?? "active",
                  why: j["why"].words, last: SupervisorCommandRun(j["last"]))
    }

    public init(id: String, name: String, command: String, folder: String = ".", limitSeconds: Int = 600, bySupervisor: Bool = false,
                times: [SupervisorSchedule] = [], events: [String] = [], lateOnce: Bool = false, perDay: Int = 10,
                overlap: Bool = false, afterCommit: Bool = false, onlyYou: Bool = false, pins: [String] = [],
                state: String = "active", why: String? = nil, last: SupervisorCommandRun? = nil) {
        self.id = id; self.name = name; self.command = command; self.folder = folder; self.limitSeconds = limitSeconds
        self.bySupervisor = bySupervisor; self.times = times; self.events = events; self.lateOnce = lateOnce
        self.perDay = perDay; self.overlap = overlap; self.afterCommit = afterCommit; self.onlyYou = onlyYou
        self.pins = pins; self.state = state; self.why = why; self.last = last
    }

    /// Why it does not run at all, in short; nil while it stands as approved.
    public var stateLine: String? {
        switch state {
        case "active": return nil
        case "changed": return "Changed since you approved it"
        default: return "Not used now"
        }
    }

    /// The terms that hold for each run: "Stops after 10 min · at most 4 a day".
    public var limits: String {
        (["Stops after \(Self.duration(seconds: limitSeconds))", "at most \(perDay) a day"]
            + (overlap ? ["may run twice at once"] : []) + (afterCommit ? ["uses files as committed"] : [])).joined(separator: " · ")
    }

    /// Why Run cannot be pressed now, or nil. The engine says the rest.
    public func blocked(by runs: [SupervisorCommandRun]) -> String? {
        stateLine ?? (!overlap && runs.contains { $0.isRunning && $0.name == name } ? "It runs already" : nil)
    }

    /// "40 s" · "10 min" · "1 h 30 min".
    static func duration(seconds: Int) -> String {
        if seconds < 60 { return "\(seconds) s" }
        let m = seconds / 60
        if m < 60 { return "\(m) min" }
        return m % 60 == 0 ? "\(m / 60) h" : "\(m / 60) h \(m % 60) min"
    }

    public static func runBody(projectId: String, name: String) -> [String: Any] { ["projectId": projectId, "action": "run", "name": name] }
    public static func withdrawBody(projectId: String, id: String) -> [String: Any] { ["projectId": projectId, "action": "withdraw", "id": id] }

    /// Who or what starts it, in words: "You · the supervisor · Mon–Fri at 08:00 · after a merge".
    public var starters: String {
        (["You"] + (bySupervisor ? ["the supervisor"] : []) + times.map(\.inSentence)
            + events.map(Self.event)).joined(separator: " · ")
    }

    public static func event(_ code: String) -> String {
        switch code {
        case "branch-merged": return "after a merge"
        case "merge-failed": return "after a failed merge"
        case "tab-closed": return "after a tab closes"
        default:
            let p = code.split(separator: ":", maxSplits: 1).map(String.init)
            if p.count == 2, p[0] == "succeeded" { return "after \(p[1]) ended well" }
            if p.count == 2, p[0] == "failed" { return "after \(p[1]) failed" }
            return SupervisorLabels.readable(code).lowercased()
        }
    }
}

public struct SupervisorCommandRun: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let commandId: String?
    public let name: String
    /// `user` | `supervisor` | `time` | `event`.
    public let by: String
    public let at: String?
    public let endedAt: String?
    public let state: String
    public let ok: Bool?
    public let exitCode: Int?
    public let seconds: Double?
    public let detail: String?
    /// The end of what the program printed: data, shown as text and never followed.
    public let tail: String?

    public init?(_ j: SupervisorJSON) {
        guard let id = j["run"].words else { return nil }
        self.init(id: id, commandId: j["commandId"].words, name: j["name"].words ?? "a command", by: j["by"].words ?? "user",
                  at: j["at"].words, endedAt: j["endedAt"].words, state: j["state"].words ?? "ended", ok: j["ok"].flag,
                  exitCode: j["exitCode"].whole, seconds: j["seconds"].number, detail: j["detail"].words, tail: j["tail"].words)
    }

    public init(id: String, commandId: String? = nil, name: String, by: String = "user", at: String?, endedAt: String? = nil,
                state: String = "ended", ok: Bool? = nil, exitCode: Int? = nil, seconds: Double? = nil, detail: String? = nil, tail: String? = nil) {
        self.id = id; self.commandId = commandId; self.name = name; self.by = by; self.at = at; self.endedAt = endedAt
        self.state = state; self.ok = ok; self.exitCode = exitCode; self.seconds = seconds; self.detail = detail; self.tail = tail
    }

    public var isRunning: Bool { state == "running" }

    /// "4 min", or nil while it runs.
    public var took: String? { isRunning ? nil : seconds.map { SupervisorCommand.duration(seconds: Int($0.rounded())) } }

    public var outcome: String {
        switch state {
        case "running": return "Running"
        case "ended": return ok == true ? "Ended well" : "Failed\(exitCode.map { " (exit \($0))" } ?? "")"
        case "time-limit": return "Stopped at its time limit"
        case "emergency-stop": return "Stopped by the emergency stop"
        case "withdrawn": return "Stopped: withdrawn"
        case "off": return "Stopped: supervisor off"
        case "engine", "cut-off": return "Cut off: MARVIN was closed"
        case "not-started": return "Did not start"
        default: return SupervisorLabels.why(state, detail) ?? ""
        }
    }

    public var starter: String {
        switch by {
        case "time": return "on time"
        case "event": return "after an event"
        default: return "by \(SupervisorLabels.person(by))"
        }
    }
}

/// A start that did not happen, or one that still waits.
public struct SupervisorCommandStart: SupervisorReadable, Equatable, Sendable, Identifiable {
    public let id: String
    public let name: String
    public let at: String?
    public let cause: String?
    public let code: String?
    public let why: String?

    public init?(_ j: SupervisorJSON) {
        guard let name = j["name"].words else { return nil }
        self.init(id: j["due"].words ?? "\(name) \(j["at"].text ?? "")", name: name, at: j["dueAt"].words ?? j["at"].words,
                  cause: j["cause"].words, code: j["code"].words, why: j["why"].words)
    }
    public init(id: String, name: String, at: String?, cause: String? = nil, code: String? = nil, why: String? = nil) {
        self.id = id; self.name = name; self.at = at; self.cause = cause; self.code = code; self.why = why
    }
}

public struct SupervisorCommands: SupervisorReadable, Equatable, Sendable {
    public struct Suggestion: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let name: String
        public let command: String
        public let folder: String
        public let why: String
        public var id: String { name + command }
        public init?(_ j: SupervisorJSON) {
            guard let command = j["command"].words else { return nil }
            self.init(name: j["name"].text ?? "", command: command, folder: j["folder"].words ?? ".", why: j["why"].text ?? "")
        }
        public init(name: String, command: String, folder: String = ".", why: String = "") {
            self.name = name; self.command = command; self.folder = folder; self.why = why
        }
    }

    public let commands: [SupervisorCommand]
    /// Newest first.
    public let runs: [SupervisorCommandRun]
    public let missed: [SupervisorCommandStart]
    public let waiting: [SupervisorCommandStart]
    /// Text of the project's own file. It is shown, never run.
    public let suggestions: [Suggestion]
    public let suggestionsError: String?
    public let maxSeconds: Int
    public let maxPerDay: Int
    public let maxText: Int

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(commands: SupervisorCommand.list(j["commands"]), runs: SupervisorCommandRun.list(j["runs"]),
                  missed: SupervisorCommandStart.list(j["missed"]), waiting: SupervisorCommandStart.list(j["waiting"]),
                  suggestions: Suggestion.list(j["suggestions"]["commands"]), suggestionsError: j["suggestions"]["error"].words,
                  maxSeconds: j["maxSeconds"].whole ?? 14_400, maxPerDay: j["maxPerDay"].whole ?? 500, maxText: j["maxText"].whole ?? 2_000)
    }
    public init(commands: [SupervisorCommand] = [], runs: [SupervisorCommandRun] = [], missed: [SupervisorCommandStart] = [],
                waiting: [SupervisorCommandStart] = [], suggestions: [Suggestion] = [], suggestionsError: String? = nil,
                maxSeconds: Int = 14_400, maxPerDay: Int = 500, maxText: Int = 2_000) {
        self.commands = commands; self.runs = runs; self.missed = missed; self.waiting = waiting
        self.suggestions = suggestions; self.suggestionsError = suggestionsError
        self.maxSeconds = maxSeconds; self.maxPerDay = maxPerDay; self.maxText = maxText
    }

    /// What needs the user first, else as the engine sends them.
    public var ordered: [SupervisorCommand] { commands.filter { $0.stateLine != nil } + commands.filter { $0.stateLine == nil } }

    /// The row's line on the Work part.
    public var summary: String {
        if let r = runs.first(where: \.isRunning) { return "\(r.name) runs" }
        if commands.isEmpty { return "None approved" }
        let off = commands.filter { $0.state != "active" }.count
        return "\(commands.count) approved" + (off > 0 ? " · \(off) need\(off == 1 ? "s" : "") you" : "") + (missed.isEmpty ? "" : " · \(missed.count) missed")
    }
}

/// What the sheet holds until the card is asked for. The engine checks the rest, and the card shows it all.
public struct SupervisorCommandDraft: Equatable, Sendable {
    /// One row of the sheet; its id stays while the time is typed.
    public struct Time: Equatable, Sendable, Identifiable {
        public let id: Int
        /// Every so often, not at a time of day.
        public let repeats: Bool
        /// Nil while what is typed is not a time.
        public var schedule: SupervisorSchedule?
    }
    public static let maxTimes = 8
    public static let maxEvents = 8

    public var name = ""
    public var command = ""
    public var folder = ""
    public var minutes = "10"
    public var perDay = "10"
    public var bySupervisor = false
    public private(set) var times: [Time] = []
    public var events: [String] = []
    public var lateOnce = false
    public var overlap = false
    public var afterCommit = false
    /// Nothing but the user's click starts it.
    public var onlyYou = false

    public init() {}
    public init(_ c: SupervisorCommand) {
        name = c.name; command = c.command; folder = c.folder == "." ? "" : c.folder
        minutes = String((c.limitSeconds + 59) / 60); perDay = String(c.perDay)
        bySupervisor = c.bySupervisor; events = c.events; lateOnce = c.lateOnce
        overlap = c.overlap; afterCommit = c.afterCommit; onlyYou = c.onlyYou
        c.times.forEach { addTime($0) }
    }
    /// The project's own file names it; the user reads it here first.
    public init(_ s: SupervisorCommands.Suggestion) {
        name = s.name; command = s.command; folder = s.folder == "." ? "" : s.folder
    }

    public mutating func addTime(_ s: SupervisorSchedule) {
        var repeats = false
        if case .every = s { repeats = true }
        times.append(Time(id: (times.map(\.id).max() ?? 0) + 1, repeats: repeats, schedule: s))
    }
    public mutating func removeTime(_ id: Int) { times.removeAll { $0.id == id } }
    public mutating func setTime(_ id: Int, _ s: SupervisorSchedule?) {
        if let i = times.firstIndex(where: { $0.id == id }) { times[i].schedule = s }
    }

    /// Something else than the user's click may start it.
    public var startsAlone: Bool { !onlyYou && !(times.isEmpty && events.isEmpty) }

    private static func trim(_ s: String) -> String { s.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// The command of this name, whose place the new one takes.
    public func replaces(_ all: SupervisorCommands) -> SupervisorCommand? { all.commands.first { $0.name == Self.trim(name) } }

    /// The first thing that keeps it from a card, or nil.
    public func problem(_ all: SupervisorCommands) -> String? {
        let (n, c) = (Self.trim(name), Self.trim(command))
        if n.isEmpty { return "Give the command a name." }
        if n.count > 40 || n.range(of: "^[a-z][a-z0-9-]*$", options: .regularExpression) == nil {
            return "A name has 1 to 40 small letters, digits or hyphens, and starts with a letter."
        }
        if c.isEmpty { return "Write the command." }
        if c.utf16.count > all.maxText { return "A command has \(all.maxText) characters at most; this one has \(c.utf16.count)." }
        guard let m = Int(Self.trim(minutes)), (1...all.maxSeconds / 60).contains(m) else { return "The time limit is 1 to \(all.maxSeconds / 60) minutes." }
        guard let d = Int(Self.trim(perDay)), (1...all.maxPerDay).contains(d) else { return "It may run 1 to \(all.maxPerDay) times a day." }
        if onlyYou { return nil }
        for t in times {
            guard let s = t.schedule else { return t.repeats ? "Write the minutes between two starts." : "Write each time like 18:00." }
            if case .every(let n) = s, !(5...10_080).contains(n) { return "Between two starts are 5 to 10080 minutes." }
        }
        return nil
    }

    /// Raises the card that shows the command in full; it gives nothing until that card is clicked.
    public func body(projectId: String) -> [String: Any] {
        var out: [String: Any] = [
            "projectId": projectId, "action": "propose", "name": Self.trim(name), "command": Self.trim(command),
            "folder": Self.trim(folder).isEmpty ? "." : Self.trim(folder),
            "limitSeconds": (Int(Self.trim(minutes)) ?? 0) * 60, "perDay": Int(Self.trim(perDay)) ?? 0,
            "startedBy": bySupervisor && !onlyYou ? ["supervisor"] : [String](),
            "times": onlyYou ? [[String: Any]]() : times.compactMap { $0.schedule?.body },
            "events": onlyYou ? [String]() : events,
            "overlap": overlap, "afterCommit": afterCommit, "onlyYou": onlyYou,
        ]
        if startsAlone { out["late"] = lateOnce ? "once" : "skip" }
        return out
    }
}

// MARK: - The backlog pull (`GET /api/supervisor/pull`)

public struct SupervisorPull: SupervisorReadable, Equatable, Sendable {
    public struct Mark: Equatable, Sendable, Identifiable {
        public let slug: String
        public let by: String
        public let at: String?
        public let reason: String?
        public var id: String { slug }
        public init(slug: String, by: String, at: String? = nil, reason: String? = nil) {
            self.slug = slug; self.by = by; self.at = at; self.reason = reason
        }
        public var marker: String { "Marked by \(SupervisorLabels.person(by))" }
    }
    public struct Row: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let slug: String
        public let sessionId: String?
        public let stage: String
        public let at: String?
        public let why: String?
        public var id: String { slug + (at ?? "") }
        public init?(_ j: SupervisorJSON) {
            guard let slug = j["slug"].words else { return nil }
            self.init(slug: slug, sessionId: j["session"].words, stage: j["stage"].words ?? "", at: j["at"].words, why: j["why"].words)
        }
        public init(slug: String, sessionId: String? = nil, stage: String, at: String? = nil, why: String? = nil) {
            self.slug = slug; self.sessionId = sessionId; self.stage = stage; self.at = at; self.why = why
        }
        /// What became of the item it took.
        public var outcome: String {
            switch stage {
            case "opening": return "Opening"
            case "open": return "Tab open"
            case "shadow": return "Would have opened"
            case "refused": return "Not opened"
            case "released": return "Free again"
            case "settled": return "Item closed"
            case "merged": return "Merged"
            default: return SupervisorLabels.why(stage, why) ?? ""
            }
        }
    }

    /// `off` | `shadow` | `on`.
    public let stage: String
    public let error: String?
    /// The policy file as it is on disk; null when there is none.
    public let policy: SupervisorJSON
    /// Present only while the file is the text the user approved.
    public let digest: String?
    public let perDay: Int?
    public let opensInMinutes: Int?
    public let today: Int
    public let marks: [Mark]
    public let waitingCode: String?
    public let waitingReason: String?
    public let pulls: [Row]

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        let marks = j["marks"].fields.map { slug, m in Mark(slug: slug, by: m["by"].words ?? "user", at: m["at"].words, reason: m["reason"].words) }
        self.init(stage: j["stage"].words ?? "off", error: j["error"].words, policy: j["policy"], digest: j["digest"].words,
                  perDay: j["perDay"].whole, opensInMinutes: j["opensInMinutes"].whole, today: j["today"].whole ?? 0,
                  marks: marks.sorted { ($0.at ?? "", $0.slug) > ($1.at ?? "", $1.slug) },
                  waitingCode: j["waiting"]["code"].words, waitingReason: j["waiting"]["reason"].words, pulls: Row.list(j["pulls"]))
    }

    public init(stage: String = "off", error: String? = nil, policy: SupervisorJSON = .null, digest: String? = nil, perDay: Int? = nil,
                opensInMinutes: Int? = nil, today: Int = 0, marks: [Mark] = [], waitingCode: String? = nil, waitingReason: String? = nil,
                pulls: [Row] = []) {
        self.stage = stage; self.error = error; self.policy = policy; self.digest = digest; self.perDay = perDay
        self.opensInMinutes = opensInMinutes; self.today = today; self.marks = marks; self.waitingCode = waitingCode
        self.waitingReason = waitingReason; self.pulls = pulls
    }

    public var summary: String {
        let count = "\(today)\(perDay.map { " of \($0)" } ?? "") today"
        switch stage {
        case "on": return "On · \(count)"
        case "shadow": return "In shadow · \(count)"
        default: return error == nil ? "Off" : "Off · needs you"
        }
    }

    public static let stages = ["off", "shadow", "on"]
    /// Up is the user's own act and shows the policy first; down never asks.
    public static func widens(from old: String, to new: String) -> Bool {
        (stages.firstIndex(of: new) ?? stages.count) > (stages.firstIndex(of: old) ?? 0)
    }

    /// The least the engine takes: one that opens tabs which ask first, and few of them.
    private static let first: SupervisorJSON = .object([
        "caps": .object(["perDay": .number(3)]), "posture": .object(["permissionStrategy": .string("gated")]),
    ])

    /// The policy that would hold: the user's own file, or a first one, with only its stage changed.
    public func proposed(_ stage: String) -> SupervisorJSON {
        var fields = (policy.fields.isEmpty ? Self.first : policy).fields
        fields["enabled"] = .bool(true)
        fields["stage"] = .string(stage)
        return .object(fields)
    }

    /// The policy says on, and the supervisor itself is in shadow: it proposes only.
    public var heldInShadow: Bool { stage == "shadow" && policy["stage"].text == "on" }

    /// What the policy's known keys mean. The whole text stands below; what is not said here is there.
    public static func lines(_ policy: SupervisorJSON) -> [String] {
        guard !policy.fields.isEmpty else { return [] }
        func tabs(_ n: Int) -> String { "\(n) tab\(n == 1 ? "" : "s")" }
        func names(_ j: SupervisorJSON) -> String? { j.texts.isEmpty ? nil : j.texts.joined(separator: ", ") }
        var out: [String] = []
        let caps = policy["caps"]
        if let n = caps["perDay"].whole { out.append("Starts at most \(tabs(n)) a day.") }
        let full = [caps["liveTabs"].whole.map { "\(tabs($0)) \($0 == 1 ? "is" : "are") open" },
                    caps["workingTabs"].whole.map { "\(tabs($0)) work\($0 == 1 ? "s" : "")" }].compactMap { $0 }
        if !full.isEmpty { out.append("Waits while \(full.joined(separator: " or ")).") }
        let hours = policy["hours"].list.compactMap { h in h["from"].text.flatMap { f in h["to"].text.map { "between \(f) and \($0)" } } }
        if !hours.isEmpty { out.append("Only \(hours.joined(separator: ", and ")).") }
        if let t = names(policy["excludeTags"]) { out.append("Leaves out items tagged \(t).") }
        if let r = names(policy["releases"]["frozen"]) { out.append("Leaves out what is planned for \(r).") }
        if let t = names(policy["releases"]["holdTags"]) { out.append("Items tagged \(t) wait while a release is open.") }
        if policy["allowBoundaryPaths"].flag == true { out.append("Takes items that name protected files too.") }
        for (name, n) in policy["needs"].fields.sorted(by: { $0.key < $1.key }) {
            if let n = n.whole { out.append("At most \(tabs(n)) at a time use\(n == 1 ? "s" : "") \(name).") }
        }
        if !policy["host"].fields.isEmpty { out.append("Waits while this Mac is busy.") }
        switch policy["posture"]["permissionStrategy"].text {
        case "gated": out.append("Each new tab asks before it changes something.")
        case "auto": out.append("Each new tab works without asking for ordinary changes.")
        case "full": out.append("Each new tab works without asking.")
        default: break
        }
        switch policy["delegation"].text {
        case "off": out.append("It does not watch these tabs.")
        case "observe": out.append("It only watches these tabs.")
        case "answer-questions": out.append("It answers these tabs' questions.")
        case "answer-confirms": out.append("It answers these tabs' questions and permission cards.")
        default: break
        }
        // Without the key both may.
        let who = policy["readyBy"].isNull ? ["owner", "supervisor"] : policy["readyBy"].texts
        out.append(who.contains("supervisor") ? "The supervisor may mark items ready too." : "Only you mark items ready.")
        return out
    }

    // MARK: Request bodies — the user's own acts

    /// Writes this policy and approves it: the click is for the text that was shown.
    public static func setBody(projectId: String, policy: SupervisorJSON) -> [String: Any] {
        ["projectId": projectId, "action": "set", "policy": plain(policy)]
    }
    public static func offBody(projectId: String) -> [String: Any] { ["projectId": projectId, "action": "off"] }
    public static func readyBody(projectId: String, slug: String) -> [String: Any] { ["projectId": projectId, "action": "ready", "id": slug] }
    public static func unreadyBody(projectId: String, slug: String) -> [String: Any] { ["projectId": projectId, "action": "unready", "id": slug] }

    private static func plain(_ j: SupervisorJSON) -> Any {
        switch j {
        case .null: return NSNull()
        case .bool(let b): return b
        case .number(let n): return Int(exactly: n).map { $0 as Any } ?? n
        case .string(let s): return s
        case .array(let a): return a.map(plain)
        case .object(let o): return o.mapValues(plain)
        }
    }
}

// MARK: - First messages (`GET /api/supervisor/templates`)

public struct SupervisorTemplates: SupervisorReadable, Equatable, Sendable {
    public struct File: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let name: String
        public let path: String
        /// `template` | `standing`.
        public let kind: String
        public let digest: String
        public let approvedAt: String?
        /// Why it is not used now.
        public let problem: String?
        public var id: String { name }
        public init?(_ j: SupervisorJSON) {
            guard let name = j["name"].words, let path = j["path"].words else { return nil }
            self.init(name: name, path: path, kind: j["kind"].words ?? "template", digest: j["digest"].text ?? "",
                      approvedAt: j["approvedAt"].words, problem: j["problem"].words)
        }
        public init(name: String, path: String, kind: String = "template", digest: String = "", approvedAt: String? = nil, problem: String? = nil) {
            self.name = name; self.path = path; self.kind = kind; self.digest = digest; self.approvedAt = approvedAt; self.problem = problem
        }
        /// The engine tells the supervisor about the user; this page tells the user.
        public var whyNotUsed: String? {
            problem.map { "Not used: " + $0.replacingOccurrences(of: "the user approved", with: "you approved").replacingOccurrences(of: "they approve", with: "you approve") }
        }
        public var kindLabel: String { kind == "standing" ? "Ends every first message" : "Frame for the brief" }
    }
    /// The text of one file as the main checkout's commit holds it: what an approval would be for.
    public struct Shown: Equatable, Sendable {
        public let path: String
        public let digest: String?
        public let text: String?
        public let error: String?
        public init(path: String, digest: String? = nil, text: String? = nil, error: String? = nil) {
            self.path = path; self.digest = digest; self.text = text; self.error = error
        }
    }

    public let files: [File]
    public let error: String?
    public let shown: Shown?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        let s = j["shown"]
        self.init(files: File.list(j["files"]), error: j["error"].words,
                  shown: s["path"].words.map { Shown(path: $0, digest: s["digest"].words, text: s["text"].text, error: s["error"].words) })
    }
    public init(files: [File] = [], error: String? = nil, shown: Shown? = nil) { self.files = files; self.error = error; self.shown = shown }

    public static let task = "{{task}}"
    public static let kinds = [(id: "template", title: "Frame for the brief"), (id: "standing", title: "Ends every first message")]

    /// Why the shown text cannot be approved this way, or nil. The engine says the same, later.
    public func problem(name: String, kind: String) -> String? {
        if name.isEmpty { return "Give it a name." }
        if name.range(of: "^[A-Za-z0-9][A-Za-z0-9._-]{0,39}$", options: .regularExpression) == nil { return "A name has up to 40 letters, digits, dots, dashes or underscores, and no spaces." }
        let places = (shown?.text ?? "").components(separatedBy: Self.task).count - 1
        if kind == "standing" { return places > 0 ? "A text that ends every message has no place for a task: \(Self.task) stands in it." : nil }
        return places > 1 ? "\(Self.task) may stand once; it stands \(places) times." : nil
    }

    /// Approves the text that was shown and no later one: its digest goes with it.
    public static func approveBody(projectId: String, name: String, kind: String, shown: Shown) -> [String: Any] {
        ["projectId": projectId, "action": "approve", "name": name, "path": shown.path, "kind": kind, "digest": shown.digest ?? ""]
    }
    public static func removeBody(projectId: String, name: String) -> [String: Any] {
        ["projectId": projectId, "action": "remove", "name": name]
    }

    public var summary: String {
        let bad = files.filter { $0.problem != nil }.count
        if files.isEmpty { return "None approved" }
        return "\(files.count) approved" + (bad > 0 ? " · \(bad) not used" : "")
    }
}

// MARK: - Its notes (`GET /api/supervisor/notes`)

public struct SupervisorNotes: SupervisorReadable, Equatable, Sendable {
    public struct Note: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let name: String
        public let text: String
        public let updatedAt: String?
        public let by: String
        public var id: String { name }
        public init?(_ j: SupervisorJSON) {
            guard let name = j["name"].words else { return nil }
            self.init(name: name, text: j["text"].text ?? "", updatedAt: j["updatedAt"].words ?? j["createdAt"].words, by: j["by"].words ?? "supervisor")
        }
        public init(name: String, text: String, updatedAt: String? = nil, by: String = "supervisor") {
            self.name = name; self.text = text; self.updatedAt = updatedAt; self.by = by
        }
    }

    public let notes: [Note]
    public let used: Int
    public let perNote: Int
    public let total: Int
    public let count: Int
    public let error: String?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        let l = j["limits"]
        self.init(notes: Note.list(j["notes"]), used: j["used"].whole ?? 0, perNote: l["perNote"].whole ?? 1_000,
                  total: l["total"].whole ?? 8_000, count: l["count"].whole ?? 40, error: j["error"].words)
    }
    public init(notes: [Note] = [], used: Int = 0, perNote: Int = 1_000, total: Int = 8_000, count: Int = 40, error: String? = nil) {
        self.notes = notes; self.used = used; self.perNote = perNote; self.total = total; self.count = count; self.error = error
    }

    /// Why this text cannot be saved, or nil. The engine says the same, later.
    public func problem(name: String, text: String) -> String? {
        let old = notes.first { $0.name == name }
        if name.trimmingCharacters(in: .whitespaces).isEmpty { return "Give the note a name." }
        if old == nil, !Self.isName(name) { return "A name has up to 60 letters, digits, dots, dashes or underscores, and no spaces." }
        if text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty { return "Write the note." }
        if text.utf16.count > perNote { return "A note has \(perNote) characters at most; this one has \(text.utf16.count)." }
        if old == nil, notes.count >= count { return "There are \(count) notes already; delete one first." }
        if used - (old?.text.utf16.count ?? 0) + text.utf16.count > total { return "All notes together have \(total) characters at most." }
        return nil
    }

    static func isName(_ name: String) -> Bool {
        name.count <= 60 && !name.contains("..") && name.range(of: "^[A-Za-z0-9][A-Za-z0-9._-]*$", options: .regularExpression) != nil
    }

    /// Newest first: what it wrote last is what the user looks for.
    public var newest: [Note] { notes.sorted { ($0.updatedAt ?? "", $1.name) > ($1.updatedAt ?? "", $0.name) } }

    /// "3 of 40 notes · 1240 of 8000 characters".
    public var room: String { "\(notes.count) of \(count) notes · \(used) of \(total) characters" }

    public static func writeBody(projectId: String, name: String, text: String) -> [String: Any] {
        ["projectId": projectId, "action": "write", "name": name, "text": text]
    }
    public static func deleteBody(projectId: String, name: String) -> [String: Any] {
        ["projectId": projectId, "action": "delete", "name": name]
    }

    public var summary: String { notes.isEmpty ? "None" : "\(notes.count) note\(notes.count == 1 ? "" : "s")" }
}

// MARK: - Places (`places` of `GET /api/supervisor/queue`)

public struct SupervisorTabPlaces: SupervisorReadable, Decodable, Equatable, Sendable {
    public struct Kind: Equatable, Sendable, Identifiable {
        public let name: String
        public let limit: Int
        public var id: String { name }
        public init(name: String, limit: Int) { self.name = name; self.limit = limit }
    }
    /// The limit on working tabs; nil is none.
    public let limit: Int?
    public let kinds: [Kind]
    public let working: Int
    /// Tabs in line for a place, oldest first, by their session id.
    public let waiting: [String]
    /// Since when each of them waits.
    public let since: [String: String]

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(limit: j["limit"].whole,
                  kinds: j["kinds"].fields.compactMap { k, v in v.whole.map { Kind(name: k, limit: $0) } }.sorted { $0.name < $1.name },
                  working: j["working"].whole ?? 0,
                  waiting: j["waiting"].texts,
                  since: Dictionary(j["waitingSince"].list.compactMap { w in w["sessionId"].words.flatMap { id in w["since"].words.map { (id, $0) } } }, uniquingKeysWith: { a, _ in a }))
    }
    public init(limit: Int? = nil, kinds: [Kind] = [], working: Int = 0, waiting: [String] = [], since: [String: String] = [:]) {
        self.limit = limit; self.kinds = kinds; self.working = working; self.waiting = waiting; self.since = since
    }

    /// "for 12 min"; nil when it is not known.
    public func waited(_ id: String, now: Date = Date()) -> String? {
        guard let at = since[id].flatMap(SessionLedger.parseISO) else { return nil }
        let minutes = Int(max(0, now.timeIntervalSince(at))) / 60
        return minutes == 0 ? "for less than a minute" : "for \(SupervisorCards.duration(minutes * 60))"
    }

    public var line: String {
        let now = limit.map { "\(working) of \($0) places taken" } ?? "\(working) working · no limit"
        return now + (waiting.isEmpty ? "" : " · \(waiting.count) in line")
    }

    /// No limit is wider than any number. A first limit narrows.
    public static func widens(from old: Int?, to new: Int?) -> Bool {
        guard let old else { return false }
        return new.map { $0 > old } ?? true
    }

    /// The exact change, before a limit is raised or taken away.
    public static func question(kind: String? = nil, from old: Int, to new: Int?) -> String {
        let of = kind.map { " of “\($0)”" } ?? ""
        guard let new else { return "Take away the limit of \(old) working tab\(old == 1 ? "" : "s")\(of)?" }
        return "Let \(new) tab\(new == 1 ? "" : "s")\(of) work at the same time instead of \(old)?"
    }

    /// Why this kind of work cannot get a limit of its own, or nil.
    public func problem(kind name: String) -> String? {
        let n = name.trimmingCharacters(in: .whitespaces)
        if n.isEmpty { return "Name the kind of work." }
        if n.range(of: "^[A-Za-z0-9._-]{1,40}$", options: .regularExpression) == nil {
            return "A kind has 1 to 40 letters, digits, dots, hyphens or underscores."
        }
        if kinds.contains(where: { $0.name == n }) { return "“\(n)” has a limit already." }
        return kinds.count >= 20 ? "There are 20 kinds already; take one away first." : nil
    }

    /// Nil is no limit.
    public static func workingBody(projectId: String, limit: Int?) -> [String: Any] {
        ["projectId": projectId, "action": "working", "limit": limit.map { $0 as Any } ?? NSNull()]
    }
    public static func kindBody(projectId: String, kind: String, limit: Int?) -> [String: Any] {
        ["projectId": projectId, "action": "kind-limit", "kind": kind, "limit": limit.map { $0 as Any } ?? NSNull()]
    }
}

// MARK: - A target of the standing merge (`authorisations` of `GET /api/supervisor/merge`, ADR-0153)

public struct SupervisorMergeTarget: SupervisorReadable, Decodable, Equatable, Sendable, Identifiable {
    public struct Script: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let path: String
        public let files: [String]
        /// Why it was put aside.
        public let stopped: String?
        public var id: String { path }
        public init?(_ j: SupervisorJSON) {
            guard let path = j["path"].words else { return nil }
            self.init(path: path, files: j["files"].texts, stopped: j["stopped"]["why"].words)
        }
        public init(path: String, files: [String], stopped: String? = nil) { self.path = path; self.files = files; self.stopped = stopped }
    }
    /// The target fails its own test: nothing merges into it until that is well.
    public struct Red: Equatable, Sendable {
        public let commit: String?
        public let reason: String
        public let report: String?
        public let at: String?
        public init(commit: String? = nil, reason: String, report: String? = nil, at: String? = nil) {
            self.commit = commit; self.reason = reason; self.report = report; self.at = at
        }
    }

    public let target: String
    public let gate: String
    public let timeoutSeconds: Int
    /// Paths that merge only inside their window, in `timeZone`.
    public let holds: [SupervisorMergeHold]
    public let timeZone: String
    public let expiresAt: String?
    public let expired: Bool
    /// Branches for one test; 1 is each alone.
    public let group: Int
    public let culprit: String?
    public let takes: [String]
    public let carries: [String]
    public let scripts: [Script]
    public let red: Red?
    /// Why the approval counts for nothing: what was approved and what stands now are not the same.
    public let refused: String?
    /// Neither ended nor refused.
    public var stands: Bool { !expired && refused == nil }
    public var id: String { target }

    /// Scripts that MARVIN runs no more until the user approves them again.
    public var putAside: [Script] { scripts.filter { $0.stopped != nil } }

    public init?(_ j: SupervisorJSON) {
        guard let target = j["target"].words else { return nil }
        let r = j["red"]
        self.init(target: target, gate: j["gate"].text ?? "", timeoutSeconds: j["timeoutSeconds"].whole ?? 0,
                  holds: j["holds"].list.compactMap { h in
                      guard let glob = h["pathGlob"].words, let from = h["window"]["from"].words, let to = h["window"]["to"].words else { return nil }
                      return SupervisorMergeHold(pathGlob: glob, window: .init(from: from, to: to))
                  }, timeZone: j["timeZone"].text ?? "",
                  expiresAt: j["expiresAt"].words, expired: j["expired"].flag ?? false, group: j["group"].whole ?? 1,
                  culprit: j["culprit"].words, takes: j["takes"].texts, carries: j["carries"].texts, scripts: Script.list(j["scripts"]),
                  red: r.isNull ? nil : Red(commit: r["commit"].words, reason: r["reason"].words ?? "Its test failed.", report: r["report"].words, at: r["at"].words),
                  refused: j["refused"].words)
    }
    public init(target: String, gate: String, timeoutSeconds: Int = 0, holds: [SupervisorMergeHold] = [], timeZone: String = "", expiresAt: String? = nil, expired: Bool = false, group: Int = 1,
                culprit: String? = nil, takes: [String] = [], carries: [String] = [], scripts: [Script] = [], red: Red? = nil, refused: String? = nil) {
        self.refused = refused
        self.target = target; self.gate = gate; self.timeoutSeconds = timeoutSeconds; self.holds = holds; self.timeZone = timeZone
        self.expiresAt = expiresAt; self.expired = expired
        self.group = group; self.culprit = culprit; self.takes = takes; self.carries = carries; self.scripts = scripts; self.red = red
    }
}
