// SupervisorRead — reading an answer of the engine without breaking on it.
//
// The supervisor's newer routes (ADR-0151 to ADR-0155) answer with lists of
// records that grow with each engine. A synthesized `Decodable` fails the whole
// answer over one field, and then the user sees nothing. These readers take
// what is there: a missing or foreign value is nil, and a list skips a record
// it cannot name. What a screen needs and does not get, it says.

import Foundation

public extension SupervisorJSON {
    static func parse(_ data: Data) -> SupervisorJSON? {
        try? JSONDecoder().decode(SupervisorJSON.self, from: data)
    }

    subscript(_ key: String) -> SupervisorJSON {
        if case .object(let o) = self { return o[key] ?? .null }
        return .null
    }

    var isNull: Bool { self == .null }
    var text: String? { if case .string(let s) = self { return s }; return nil }
    var number: Double? { if case .number(let n) = self { return n }; return nil }
    /// A whole number. One that does not fit is no number, never a crash.
    var whole: Int? { number.flatMap { Int(exactly: $0.rounded()) } }
    var flag: Bool? { if case .bool(let b) = self { return b }; return nil }
    var list: [SupervisorJSON] { if case .array(let a) = self { return a }; return [] }
    var fields: [String: SupervisorJSON] { if case .object(let o) = self { return o }; return [:] }
    var texts: [String] { list.compactMap(\.text) }
    /// A text that says something.
    var words: String? { text.flatMap { $0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : $0 } }
}

/// One answer read this way.
public protocol SupervisorReadable {
    init?(_ json: SupervisorJSON)
}

public extension SupervisorReadable {
    static func read(_ data: Data) -> Self? { SupervisorJSON.parse(data).flatMap(Self.init) }
    static func list(_ json: SupervisorJSON) -> [Self] { json.list.compactMap(Self.init) }
}

/// The same reading inside a record that decodes the usual way. It fails only when nothing of the value is known.
public extension SupervisorReadable where Self: Decodable {
    init(from decoder: Decoder) throws {
        guard let v = Self(try SupervisorJSON(from: decoder)) else {
            throw DecodingError.dataCorrupted(.init(codingPath: decoder.codingPath, debugDescription: "Not a \(Self.self)"))
        }
        self = v
    }
}

/// Dates as the supervisor's screens write them, in one place.
public enum SupervisorDates {
    /// "14:02" today, "Yesterday 14:02", else "28 Jan, 14:02" (with the year when it is another one).
    public static func moment(_ iso: String?, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        guard let iso, let d = SessionLedger.parseISO(iso) else { return "" }
        return moment(d, now: now, timeZone: timeZone)
    }

    public static func moment(_ d: Date, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let cal = calendar(timeZone)
        let clock = format(d, "HH:mm", timeZone)
        if cal.isDate(d, inSameDayAs: now) { return clock }
        if let y = cal.date(byAdding: .day, value: -1, to: now), cal.isDate(d, inSameDayAs: y) { return "Yesterday \(clock)" }
        return "\(day(d, now: now, timeZone: timeZone)), \(clock)"
    }

    /// "14:02", under a heading that names the day.
    public static func clock(_ iso: String, timeZone: TimeZone = .current) -> String {
        SessionLedger.parseISO(iso).map { format($0, "HH:mm", timeZone) } ?? ""
    }

    /// "28 Jan"; with the year when it is another one.
    public static func day(_ d: Date, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        let cal = calendar(timeZone)
        let same = cal.component(.year, from: d) == cal.component(.year, from: now)
        return format(d, same ? "d MMM" : "d MMM yyyy", timeZone)
    }

    /// "until 28 Jan", "until 16:30" when it ends today, "ended" when it is over.
    public static func until(_ iso: String?, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        guard let iso, let d = SessionLedger.parseISO(iso) else { return "no end known" }
        if d <= now { return "ended" }
        if calendar(timeZone).isDate(d, inSameDayAs: now) { return "until \(format(d, "HH:mm", timeZone))" }
        return "until \(day(d, now: now, timeZone: timeZone))"
    }

    /// The heading of a day in a list that is newest first.
    public static func heading(_ iso: String, now: Date = Date(), timeZone: TimeZone = .current) -> String {
        guard let d = SessionLedger.parseISO(iso) else { return "Earlier" }
        let cal = calendar(timeZone)
        if cal.isDate(d, inSameDayAs: now) { return "Today" }
        if let y = cal.date(byAdding: .day, value: -1, to: now), cal.isDate(d, inSameDayAs: y) { return "Yesterday" }
        return day(d, now: now, timeZone: timeZone)
    }

    public static func iso(_ d: Date) -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: d)
    }

    private static func calendar(_ zone: TimeZone) -> Calendar {
        var cal = Calendar(identifier: .gregorian)
        cal.timeZone = zone
        return cal
    }

    private static func format(_ d: Date, _ pattern: String, _ zone: TimeZone) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.timeZone = zone
        f.dateFormat = pattern
        return f.string(from: d)
    }
}

/// What a page knows: the engine's last answer, and why there is no newer one.
/// The old answer stays on screen beside the reason.
public struct SupervisorAnswer<Value: Equatable & Sendable>: Equatable, Sendable {
    public var value: Value?
    public var problem: SupervisorProblem?
    public init(_ value: Value? = nil, problem: SupervisorProblem? = nil) { self.value = value; self.problem = problem }
}

public enum SupervisorProblem: Equatable, Sendable {
    /// The engine has no such route.
    case tooOld
    /// Its reason, in its own words.
    case refused(String)
    case silent

    /// The engine names an address it does not have; a known one says why it refuses.
    public static func of(status: Int, message: String, code: String? = nil) -> SupervisorProblem {
        status == 405 || code == "no-such-address" || (status == 404 && message == "HTTP 404") ? .tooOld : .refused(message)
    }

    public var headline: String {
        switch self {
        case .tooOld: return "This needs a newer engine"
        case .refused: return "MARVIN's engine refused"
        case .silent: return "MARVIN's engine did not answer"
        }
    }
    public var detail: String? {
        switch self {
        case .tooOld: return "Update MARVIN to use it."
        case .refused(let why): return why
        case .silent: return nil
        }
    }
}

// MARK: - What is sent

/// The routes behind the workspace's pages.
public enum SupervisorRoute: String, Sendable {
    case mandates, grants, decided, commands, pull, templates, notes, machine, reminders, web, report
    /// Below `/api/supervisor`, as the engine's table of rights names it.
    public var below: String { "/\(rawValue)" }
    public var path: String { "api/supervisor\(below)" }
}

/// The requests that belong to no page. Those of a page stand beside what it reads.
public enum SupervisorRequest {
    /// The user's click on a card. The edits are theirs too. `item` is the card as it was drawn: its digest says
    /// which act was answered, and the engine does nothing when the card has another one by now.
    public static func click(projectId: String, item: SupervisorInboxItem, actionId: String, edits: [String: Any]? = nil) -> [String: Any] {
        var body: [String: Any] = ["projectId": projectId, "id": item.id, "actionId": actionId]
        if let digest = item.rawAct?.digest { body["digest"] = digest }
        if let edits { body["edits"] = edits }
        return body
    }
    public static func control(projectId: String, action: String, extra: [String: Any] = [:]) -> [String: Any] {
        extra.merging(["projectId": projectId, "action": action]) { _, own in own }
    }
    public static func stopFollow(projectId: String, id: String) -> [String: Any] {
        ["projectId": projectId, "action": "stop", "id": id]
    }
}
