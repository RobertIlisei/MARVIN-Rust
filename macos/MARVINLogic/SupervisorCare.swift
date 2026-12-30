// SupervisorCare — the limits and habits around the supervisor: the Mac's
// limits, reminders, web sites and the daily report (ADR-0152, ADR-0155).
//
// Each form has the same shape: what the engine answered, a draft of texts the
// user types, the reason it cannot be saved yet, and the body to send. The
// engine checks again, and its refusal is shown.

import Foundation

// MARK: - The Mac's limits (`GET /api/supervisor/machine`)

public struct SupervisorMachine: SupervisorReadable, Equatable, Sendable {
    /// One number the user may set. `floor` limits say "at least", the others "at most".
    public struct Field: Equatable, Sendable, Identifiable {
        public let id: String
        public let title: String
        public let unit: String
        public let least: Double
        public let most: Double
        public let isFloor: Bool
        /// Its field in `now`; nil when nothing is measured for it.
        public let reading: String?
    }

    public static let fields: [Field] = [
        Field(id: "minFreeMemoryPct", title: "Free memory, at least", unit: "%", least: 1, most: 80, isFloor: true, reading: "freeMemoryPct"),
        Field(id: "maxSwapGb", title: "Swap in use, at most", unit: "GB", least: 0.5, most: 512, isFloor: false, reading: "swapGb"),
        Field(id: "minFreeDiskGb", title: "Free disk, at least", unit: "GB", least: 1, most: 4096, isFloor: true, reading: "freeDiskGb"),
        Field(id: "maxLoadPerCore", title: "Load for each processor, at most", unit: "", least: 0.5, most: 20, isFloor: false, reading: "loadPerCore"),
        Field(id: "maxProgramGb", title: "One program of a tab, at most", unit: "GB", least: 0.1, most: 512, isFloor: false, reading: nil),
    ]

    /// Only the limits that are set.
    public let limits: [String: Double]
    public let stopPrograms: Bool
    public let now: [String: Double]
    public let error: String?
    /// Why nothing new starts at this moment.
    public let held: String?
    /// Why the limit for one program holds none of them at this moment.
    public let programsError: String?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(limits: j["limits"].fields.compactMapValues(\.number), stopPrograms: j["limits"]["stopPrograms"].flag ?? false,
                  now: j["now"].fields.compactMapValues(\.number), error: j["error"].words, held: j["held"].words, programsError: j["programsError"].words)
    }
    public init(limits: [String: Double] = [:], stopPrograms: Bool = false, now: [String: Double] = [:], error: String? = nil, held: String? = nil, programsError: String? = nil) {
        self.limits = limits; self.stopPrograms = stopPrograms; self.now = now; self.error = error; self.held = held
        self.programsError = programsError
    }

    public static func amount(_ v: Double) -> String {
        v.rounded() == v ? String(Int(v)) : String(format: "%.1f", v)
    }

    public var summary: String {
        if held != nil { return "Waits: the Mac is at its limit" }
        if programsError != nil { return "Programs could not be read" }
        return limits.isEmpty ? "None set" : "\(limits.count) set"
    }

    /// Texts by field id. An empty one is no limit; a comma counts as a point.
    public static func parse(_ texts: [String: String]) -> (values: [String: Double], problems: [String: String]) {
        var values: [String: Double] = [:], problems: [String: String] = [:]
        for f in fields {
            let t = (texts[f.id] ?? "").trimmingCharacters(in: .whitespaces).replacingOccurrences(of: ",", with: ".")
            if t.isEmpty { continue }
            if let v = Double(t), (f.least...f.most).contains(v) { values[f.id] = v }
            else { problems[f.id] = "\(amount(f.least)) to \(amount(f.most))\(f.unit.isEmpty ? "" : " \(f.unit)"), or empty for no limit." }
        }
        return (values, problems)
    }

    /// A higher floor or a lower ceiling holds more back. Taking a limit away, or loosening one, asks.
    public func widens(to values: [String: Double], stopPrograms: Bool) -> Bool { !wider(to: values, stopPrograms: stopPrograms).isEmpty }

    /// Each change that holds less back or lets MARVIN do more: "Swap in use, at most: 4 GB → no limit".
    public func wider(to values: [String: Double], stopPrograms: Bool) -> [String] {
        var out = Self.fields.compactMap { f -> String? in
            guard let old = limits[f.id] else { return nil }
            let new = values[f.id]
            if let new, f.isFloor ? new >= old : new <= old { return nil }
            return "\(f.title): \(Self.amount(old, f.unit)) → \(new.map { Self.amount($0, f.unit) } ?? "no limit")"
        }
        if stopPrograms, !self.stopPrograms, values["maxProgramGb"] != nil { out.append("MARVIN ends a program over your limit, with all it started") }
        return out
    }

    public static func amount(_ v: Double, _ unit: String) -> String { unit.isEmpty ? amount(v) : "\(amount(v)) \(unit)" }

    /// The limits as the form's texts.
    public var texts: [String: String] { limits.mapValues(Self.amount) }

    public func isChanged(_ values: [String: Double], stopPrograms: Bool) -> Bool {
        values != limits || (stopPrograms && values["maxProgramGb"] != nil) != self.stopPrograms
    }

    public static func body(_ values: [String: Double], stopPrograms: Bool) -> [String: Any] {
        var limits: [String: Any] = values
        // Ending programs needs the limit it goes by.
        limits["stopPrograms"] = stopPrograms && values["maxProgramGb"] != nil
        return ["limits": limits]
    }
}

// MARK: - Reminders (`GET /api/supervisor/reminders`)

public struct SupervisorReminders: SupervisorReadable, Equatable, Sendable {
    /// Nil is never.
    public let afterMinutes: Int?
    public let quietFrom: String?
    public let quietTo: String?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j["reminders"] else { return nil }
        let r = j["reminders"]
        self.init(afterMinutes: r["afterMinutes"].whole, quietFrom: r["quiet"]["from"].words, quietTo: r["quiet"]["to"].words)
    }
    public init(afterMinutes: Int?, quietFrom: String? = nil, quietTo: String? = nil) {
        self.afterMinutes = afterMinutes; self.quietFrom = quietFrom; self.quietTo = quietTo
    }

    public static let choices = [15, 30, 60, 120, 240, 480]
    /// The choices with the value that is set, when that is another one.
    public static func choices(with set: Int?) -> [Int] { Set(choices + (set.map { [$0] } ?? [])).sorted() }
    public static func words(_ minutes: Int?) -> String {
        guard let n = minutes else { return "Never" }
        if n < 60 { return "After \(n) min" }
        return n % 60 == 0 ? "After \(n / 60) h" : "After \(n / 60) h \(n % 60) min"
    }

    public var summary: String {
        guard afterMinutes != nil else { return "Never" }
        guard let quietFrom, let quietTo else { return Self.words(afterMinutes) }
        return "\(Self.words(afterMinutes)) · quiet \(quietFrom)–\(quietTo)"
    }

    public static func problem(after: Int?, quiet: (String, String)?) -> String? {
        if let after, !(5...1_440).contains(after) { return "5 to 1440 minutes." }
        guard let quiet else { return nil }
        guard let from = SupervisorSchedule.clock(quiet.0), let to = SupervisorSchedule.clock(quiet.1) else { return "Write the quiet hours like 22:00." }
        return from == to ? "The quiet hours start and end at the same time." : nil
    }

    public static func body(after: Int?, quiet: (String, String)?) -> [String: Any] {
        let hours: Any = quiet.flatMap { q in
            SupervisorSchedule.clock(q.0).flatMap { f in SupervisorSchedule.clock(q.1).map { ["from": f, "to": $0] } }
        } ?? NSNull()
        return ["reminders": ["afterMinutes": after.map { $0 as Any } ?? NSNull(), "quiet": hours] as [String: Any]]
    }
}

// MARK: - Web sites (`GET /api/supervisor/web`)

public struct SupervisorWeb: SupervisorReadable, Equatable, Sendable {
    public let domains: [String]
    public let perDay: Int
    public let usedToday: Int
    public let maxDomains: Int
    public let maxPerDay: Int
    public let error: String?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        self.init(domains: j["sources"]["domains"].texts, perDay: j["sources"]["perDay"].whole ?? 20, usedToday: j["usedToday"].whole ?? 0,
                  maxDomains: j["maxDomains"].whole ?? 30, maxPerDay: j["maxPerDay"].whole ?? 100, error: j["error"].words)
    }
    public init(domains: [String] = [], perDay: Int = 20, usedToday: Int = 0, maxDomains: Int = 30, maxPerDay: Int = 100, error: String? = nil) {
        self.domains = domains; self.perDay = perDay; self.usedToday = usedToday; self.maxDomains = maxDomains; self.maxPerDay = maxPerDay; self.error = error
    }

    public var summary: String {
        domains.isEmpty ? "None: it cannot look anything up" : "\(domains.count) site\(domains.count == 1 ? "" : "s") · \(usedToday) of \(perDay) today"
    }

    /// "https://Docs.Example.com/guide" → "docs.example.com"; nil when no name is in it.
    public static func domain(_ typed: String) -> String? {
        var t = typed.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        if let r = t.range(of: "://") { t = String(t[r.upperBound...]) }
        t = String(t.prefix { !"/?#:".contains($0) })
        let labels = t.split(separator: ".", omittingEmptySubsequences: false)
        guard labels.count >= 2, labels.allSatisfy({ !$0.isEmpty && $0.allSatisfy { $0.isLetter || $0.isNumber || $0 == "-" } }) else { return nil }
        return t
    }

    /// Another site or a higher number is a right; less of either is not.
    public func widens(to new: [String], perDay: Int) -> Bool { !wider(to: new, perDay: perDay).isEmpty }

    /// Each change that lets it read more, in words.
    public func wider(to new: [String], perDay: Int) -> [String] {
        let added = new.filter { !domains.contains($0) }
        return (added.isEmpty ? [] : ["It may read \(added.joined(separator: ", "))"])
            + (perDay > self.perDay ? ["Look-ups a day: \(self.perDay) → \(perDay)"] : [])
    }

    /// Why this name cannot join the list, or nil.
    public func problem(adding typed: String, to list: [String]) -> String? {
        guard let name = Self.domain(typed) else { return "Write the name of a site, like docs.example.com." }
        if list.contains(name) { return "\(name) is on the list already." }
        return list.count >= maxDomains ? "\(maxDomains) sites at most." : nil
    }

    public static func body(projectId: String, domains: [String], perDay: Int) -> [String: Any] {
        ["projectId": projectId, "sources": ["domains": domains, "perDay": perDay] as [String: Any]]
    }
}

// MARK: - Report and status page (`GET /api/supervisor/report`)

public struct SupervisorReport: SupervisorReadable, Equatable, Sendable {
    public struct Section: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let id: String
        public let title: String
        public let lines: [String]
        public init?(_ j: SupervisorJSON) {
            guard let id = j["id"].words else { return nil }
            self.init(id: id, title: j["title"].words ?? SupervisorLabels.readable(id), lines: j["lines"].texts)
        }
        public init(id: String, title: String, lines: [String]) { self.id = id; self.title = title; self.lines = lines }
    }
    public struct Past: SupervisorReadable, Equatable, Sendable, Identifiable {
        public let id: String
        public let day: String
        public let at: String?
        public let text: String
        public init?(_ j: SupervisorJSON) {
            guard let id = j["id"].words else { return nil }
            self.init(id: id, day: j["day"].text ?? "", at: j["at"].words, text: j["text"].text ?? "")
        }
        public init(id: String, day: String, at: String? = nil, text: String) { self.id = id; self.day = day; self.at = at; self.text = text }
    }

    /// Nil is never.
    public let schedule: SupervisorSchedule?
    public let title: String?
    /// The status in one line, in the engine's words.
    public let state: String?
    public let since: String?
    public let sections: [Section]
    /// The same page as Markdown, for copying.
    public let text: String?
    /// What in the project's own page file was not used.
    public let shapeError: String?
    /// Newest first.
    public let reports: [Past]
    public let error: String?

    public init?(_ j: SupervisorJSON) {
        guard case .object = j else { return nil }
        let p = j["page"]
        self.init(schedule: SupervisorSchedule(j["at"]), title: p["title"].words, state: p["state"].words, since: p["since"].words,
                  sections: Section.list(p["sections"]), text: p["text"].words, shapeError: p["shapeError"].words,
                  reports: Past.list(j["reports"]), error: j["error"].words)
    }
    public init(schedule: SupervisorSchedule? = nil, title: String? = nil, state: String? = nil, since: String? = nil, sections: [Section] = [],
                text: String? = nil, shapeError: String? = nil, reports: [Past] = [], error: String? = nil) {
        self.schedule = schedule; self.title = title; self.state = state; self.since = since; self.sections = sections
        self.text = text; self.shapeError = shapeError; self.reports = reports; self.error = error
    }

    /// Sections with something in them. An empty day is said in one line, not in eight headings.
    public var filled: [Section] { sections.filter { !$0.lines.isEmpty } }

    /// What waits and what went wrong, then when the next report comes.
    public var summary: String {
        func count(_ id: String) -> (String, Int)? {
            guard let lines = sections.first(where: { $0.id == id })?.lines, !lines.isEmpty else { return nil }
            // The engine cuts a long section and says so in a line of its own.
            let cut = lines.contains { ($0.hasPrefix("and ") && $0.hasSuffix(" more")) || $0.hasSuffix("older ones are left out") }
            return (cut ? "\(lines.count - 1)+" : "\(lines.count)", lines.count)
        }
        let parts = [count("waiting").map { "\($0.0) wait\($0.1 == 1 ? "s" : "") for you" }, count("wrong").map { "\($0.0) went wrong" }].compactMap { $0 }
        return (parts + [reportLine]).joined(separator: " · ")
    }

    public var reportLine: String {
        guard let schedule else { return "No daily report" }
        if case .at(let clock, let days) = schedule, Set(days).isEmpty || Set(days).count == 7 { return "Daily report at \(clock)" }
        return "Report: \(schedule.words)"
    }

    /// A report that was kept is Markdown of a known shape: a title, the state, headings with their lines.
    /// What does not fit is kept as a line, so nothing of it is lost.
    public static func read(text: String) -> (state: String?, sections: [Section]) {
        var state: String?, out: [Section] = []
        for raw in text.split(whereSeparator: \.isNewline) {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty || line.hasPrefix("# ") { continue }
            if line.hasPrefix("## ") { out.append(Section(id: "\(out.count)", title: String(line.dropFirst(3)), lines: [])); continue }
            let words = line.hasPrefix("- ") ? String(line.dropFirst(2)) : line
            if let last = out.last {
                if words == "Nothing.", last.lines.isEmpty { continue }
                out[out.count - 1] = Section(id: last.id, title: last.title, lines: last.lines + [words])
            } else { state = [state, words].compactMap { $0 }.joined(separator: " ") }
        }
        return (state, out.filter { !$0.lines.isEmpty })
    }

    public static func body(projectId: String, schedule: SupervisorSchedule?) -> [String: Any] {
        ["projectId": projectId, "at": schedule.map { $0.body as Any } ?? NSNull()]
    }
}
