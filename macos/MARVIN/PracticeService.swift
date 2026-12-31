// PracticeService — ADR-0105.
// Reads and mutates the practice loop over the engine's /api/practice
// routes. @MainActor singleton, mirroring BacklogService conventions
// (x-marvin-client header, JSON, no-store). Every change is signed with the
// user's key: only the user's own hand changes a rule (ADR-0158).

import Foundation
import MARVINLogic

struct PracticeSessionEntry: Codable, Equatable {
    let count: Int
    let cost: Double
    let lastAt: String
    let detail: String
}

struct PracticeBaseline: Codable, Equatable {
    let hits: Int
    let sessions: Int
    let rate: Double
}

struct PracticeFinding: Codable, Identifiable, Equatable {
    let id: String
    let kind: String
    /// failure | success
    let polarity: String
    /// observed | proposed | active | regressed | confirmed | dismissed | report | practice
    let state: String
    let firstSeen: String
    let lastSeen: String
    let sessions: [String: PracticeSessionEntry]
    let distinctSessions: Int
    let costTotal: Double
    let rate: Double?
    let value: Double
    let dismissReason: String?
    let fixNote: String?
    let ruleId: String?
    /// The rule that the dismissal switched off.
    var retiredRuleId: String?
    let sessionsAfter: Int?
    let recurrenceAfter: Int?
    /// The sessions this hit when the fix or rule was accepted.
    /// Nil for one accepted before baselines were kept and since aged out.
    let baseline: PracticeBaseline?
    /// `recurrenceAfter / sessionsAfter`.
    let rateAfter: Double?
    /// Cost unit label, e.g. "commits", "seconds waited".
    let unit: String
    /// False for report-only kinds — no rule can be made from them.
    let template: Bool
    /// The finding as a plain sentence, and what can be done about one that no
    /// rule can change.
    var say: String?
    var advice: String?
    var aboutMarvin: Bool?
    /// Where a rule from it can work, and which of these is recommended.
    var places: [String]?
    var recommended: String?
    /// What the rule would tell the assistant, and how firm it would be. Without
    /// both, nobody can accept it (`PracticeConsent.Offer`).
    var ruleText: String?
    var tier: String?
    /// The same in a sentence for the user.
    var ruleSay: String?
    /// The working rule that already takes care of it, as a sentence.
    var coveredBy: String?

    /// The main line: a sentence, or the id when the engine has none.
    var title: String { say ?? id }

    var isSuccess: Bool { polarity == "success" }
    var latestDetail: String {
        sessions.values.max(by: { $0.lastAt < $1.lastAt })?.detail ?? ""
    }
}

struct PracticeRuleMetrics: Codable, Equatable {
    let fired: Int
    let lastFiredAt: String?
    let bypasses: Int
}

struct PracticeRuleScope: Codable, Equatable {
    let projectId: String?
}

struct PracticeRule: Codable, Identifiable, Equatable {
    let id: String
    /// A hand-written gate exposed as a row (ADR-0105 phase 3).
    let builtin: Bool?
    let fingerprint: String
    let title: String
    /// prompt | nudge | deny
    let tier: String
    let message: String
    /// active | retired
    let status: String
    let scope: PracticeRuleScope
    let metrics: PracticeRuleMetrics
    let acceptedAt: String
    let updatedAt: String
    /// Phase 6 — confirmed here and in other projects.
    let suggestGlobal: Bool?
    let confirmedIn: Int?
    var say: String?
    /// When it acts, as a sentence.
    var whenText: String?
    /// always | twice
    var brake: String?
    /// The project file that holds this rule's line.
    var inFile: String?
    /// The levels at which this rule does something.
    var levels: [String]?
    /// What holds in place of a level the user chose and the rule does not have.
    var note: String?
    /// What MARVIN's own words ask for, in a sentence for the user.
    var ruleSay: String?

    var isGlobal: Bool { scope.projectId == nil }
    var isBuiltin: Bool { builtin ?? false }
}

struct PracticeRun: Codable, Identifiable, Equatable {
    let at: String
    let durationMs: Int
    let sessionsRead: Int
    let sessionsSkippedLive: Int
    let occurrences: Int
    let findingsNew: Int
    let recurring: Int
    let proposed: Int
    let confirmed: Int
    let regressed: Int
    let trigger: String
    var id: String { at }
}

struct PracticeThresholds: Codable, Equatable {
    var minSessions: Int
    var minValue: Double
}

struct PracticeWeights: Codable, Equatable {
    var recurrence: Double
    var cost: Double
    var rate: Double
    var reliability: Double
    var actionability: Double
    var decay: Double
}

struct PracticeFitProvenance: Codable, Equatable {
    let at: String
    let samples: Int
    let labelled: Int
    let method: String
    let rho: Double
}

struct PracticeConfig: Codable, Equatable {
    var enabled: Bool
    var hour: Int
    var thresholds: PracticeThresholds
    var verifyWindow: Int
    /// Sessions older than this age out of every count (2026-09-09).
    var windowDays: Int?
    var weights: PracticeWeights?
    var fit: PracticeFitProvenance?
}

struct PracticeFit: Codable, Equatable {
    let weights: PracticeWeights
    let method: String
    let samples: Int
    let labelled: Int
    let rhoBefore: Double
    let rhoAfter: Double
    let current: PracticeWeights
}

struct PracticeDraft: Codable, Equatable {
    let message: String
    let rationale: String
    let costUsd: Double?
}

struct PracticeStarterRule: Codable, Identifiable, Equatable {
    let ruleId: String
    let fingerprint: String
    let title: String
    let tier: String
    let message: String
    let confirmedIn: [String]
    var id: String { ruleId }
}

struct PracticeChoice: Codable, Equatable {
    /// blank | template | own
    let set: String
    let from: String
    let chosen: Bool
}

/// One of MARVIN's working rules as it works in this project (ADR-0158).
struct PracticeWorkingRule: Codable, Identifiable, Equatable {
    let id: String
    let say: String?
    let on: Bool
    let tier: String
    let builtTier: String
    /// When it gives way, if it does not always stop: once | twice | session | "".
    let passes: String
    let canAlways: Bool
    let brake: String?
    let message: String?
    let fired: Double
    let bypasses: Double
    /// False for a rule that MARVIN cannot count.
    var counted: Bool?
    /// When its count began.
    var since: String?
    /// The levels at which this rule does something.
    var levels: [String]?
    /// What holds in place of a level the user chose and the rule does not have.
    var note: String?

    var title: String { say ?? id }
}

struct PracticeKept: Codable, Equatable {
    let file: String
    let at: String
}

struct PracticeSwitch: Codable, Equatable {
    let on: [String]
    let off: [String]
    let changed: [String]
    let ownRules: Bool
    let endsReview: Bool
    let warning: String?
}

struct PracticeTryExample: Codable, Equatable {
    let sessionId: String
    let at: String
    let tool: String
    let what: String
}

struct PracticeTry: Codable, Equatable {
    let days: Int
    let watched: Bool
    let fired: Int
    let sessions: Int
    let read: Int
    let inWindow: Int
    let complete: Bool
    let estimate: Bool
    let examples: [PracticeTryExample]

    var text: String {
        PracticeTryWords.text(watched: watched, fired: fired, sessions: sessions, read: read,
                              inWindow: inWindow, days: days, complete: complete, estimate: estimate)
    }
}

/// The project's instruction file as it is and as it would be.
struct PracticeLine: Codable, Equatable {
    let file: String
    let path: String
    let exists: Bool
    let mtime: Double?
    let line: String
    let already: Bool
    let before: String
    let after: String
}

struct PracticeView: Codable, Equatable {
    let projectId: String
    let config: PracticeConfig
    let sessionsSeen: Int
    let starters: [PracticeStarterRule]
    let findings: [PracticeFinding]
    let rules: [PracticeRule]
    let runs: [PracticeRun]
    let lastRun: PracticeRun?
    var choice: PracticeChoice?
    /// Nobody chose yet and this is the first project.
    var ask: Bool?
    var working: [PracticeWorkingRule]?
    /// The damaged rules file that was kept, and why the present one cannot
    /// be used, in the system's words.
    var rulesKept: PracticeKept?
    var rulesUnreadable: String?
    var setsDamaged: Bool?
    /// Findings left out because the rule they are about is off here.
    var offFindings: Int?
    /// Records of the lists above that could not be read.
    var unreadable: Int?
}

extension PracticeView {
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        var left = 0
        func list<T: Decodable>(_ type: T.Type, _ key: CodingKeys) throws -> [T] {
            let read = try c.decode(ReadableList<T>.self, forKey: key)
            left += read.left
            return read.items
        }
        self.init(projectId: try c.decode(String.self, forKey: .projectId), config: try c.decode(PracticeConfig.self, forKey: .config),
                  sessionsSeen: try c.decode(Int.self, forKey: .sessionsSeen), starters: try list(PracticeStarterRule.self, .starters),
                  findings: try list(PracticeFinding.self, .findings), rules: try list(PracticeRule.self, .rules),
                  runs: try list(PracticeRun.self, .runs), lastRun: try? c.decodeIfPresent(PracticeRun.self, forKey: .lastRun),
                  choice: try c.decodeIfPresent(PracticeChoice.self, forKey: .choice), ask: try c.decodeIfPresent(Bool.self, forKey: .ask),
                  working: c.contains(.working) ? try list(PracticeWorkingRule.self, .working) : nil,
                  rulesKept: try? c.decodeIfPresent(PracticeKept.self, forKey: .rulesKept),
                  rulesUnreadable: try c.decodeIfPresent(String.self, forKey: .rulesUnreadable),
                  setsDamaged: try c.decodeIfPresent(Bool.self, forKey: .setsDamaged), offFindings: try c.decodeIfPresent(Int.self, forKey: .offFindings))
        unreadable = left
    }
}

@MainActor
final class PracticeService {
    static let shared = PracticeService()

    private let baseURL = ServerConfig.baseURL
    /// A backtest over a few hundred transcripts is I/O bound; give it room.
    private let session = UserKey.makeSession { $0.timeoutIntervalForRequest = 120 }
    private init() {}

    private struct RunResponse: Decodable { let run: PracticeRun; let view: PracticeView }
    private struct MutationResponse: Decodable { let ok: Bool; let error: String?; let view: PracticeView?; let ruleStillRetired: Bool? }
    private struct ConfigResponse: Decodable { let config: PracticeConfig }

    func load(projectId: String) async throws -> PracticeView {
        var comps = URLComponents(url: baseURL.appendingPathComponent("api/practice"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "projectId", value: projectId)]
        var req = URLRequest(url: comps.url!)
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        let (data, response) = try await UserKey.send(req, over: session)
        try Self.check(response, data)
        return try JSONDecoder().decode(PracticeView.self, from: data)
    }

    func run(projectId: String, force: Bool) async throws -> PracticeView {
        let data = try await post("api/practice/run", ["projectId": projectId, "force": force])
        return try JSONDecoder().decode(RunResponse.self, from: data).view
    }

    func approve(projectId: String, id: String, tier: String?, global: Bool, shown: String, message: String? = nil) async throws -> PracticeView {
        try await mutate("api/practice/findings",
                         PracticeConsent.approval(projectId: projectId, id: id, tier: tier, global: global, shown: shown, message: message))
    }

    func dismiss(projectId: String, id: String, reason: String) async throws -> PracticeView {
        try await mutate("api/practice/findings", ["projectId": projectId, "id": id, "action": "dismiss", "reason": reason])
    }

    /// Take a dismissal or "solved" back. True: the rule that the dismissal
    /// switched off stays off.
    func undismiss(projectId: String, id: String) async throws -> (view: PracticeView, stillRetired: Bool) {
        let body = ["projectId": projectId, "id": id, "action": "undismiss"]
        let data = try await post("api/practice/findings", body)
        let answer = try JSONDecoder().decode(MutationResponse.self, from: data)
        guard answer.ok, let view = answer.view else { throw PracticeError.server(answer.error ?? "practice: the change was not made") }
        return (view, answer.ruleStillRetired == true)
    }

    /// Clear findings, watermarks and runs; rules stay (2026-09-09).
    func resetFindings(projectId: String) async throws -> PracticeView {
        try await mutate("api/practice/findings", ["projectId": projectId, "action": "reset"])
    }

    func markFixed(projectId: String, id: String, note: String) async throws -> PracticeView {
        try await mutate("api/practice/findings", ["projectId": projectId, "id": id, "action": "fixed", "reason": note])
    }

    func escalate(projectId: String, id: String) async throws -> PracticeView {
        try await mutate("api/practice/findings", ["projectId": projectId, "id": id, "action": "escalate"])
    }

    func updateRule(projectId: String, id: String, tier: String? = nil, status: String? = nil, global: Bool? = nil, message: String? = nil, brake: String? = nil, confirmed: Bool = false) async throws -> PracticeView {
        var body: [String: Any] = ["projectId": projectId, "id": id, "confirm": confirmed]
        if let tier { body["tier"] = tier }
        if let status { body["status"] = status }
        if let global { body["global"] = global }
        if let message { body["message"] = message }
        if let brake { body["brake"] = brake }
        return try await mutate("api/practice/rules", body)
    }

    // MARK: Working rules (ADR-0156, ADR-0158)

    private struct SwitchResponse: Decodable { let preview: PracticeSwitch }
    private struct WarningResponse: Decodable { let warning: String? }

    /// What a switch of the rule set would change.
    func previewSet(projectId: String, set: String, from: String?, forNew: Bool) async throws -> PracticeSwitch {
        var body: [String: Any] = ["projectId": projectId, "set": set, "default": forNew, "dryRun": true]
        if let from { body["from"] = from }
        return try JSONDecoder().decode(SwitchResponse.self, from: try await post("api/practice/set", body)).preview
    }

    /// `confirmed` is the user's yes to losing the review before a commit.
    func chooseSet(projectId: String, set: String, from: String?, forNew: Bool, confirmed: Bool) async throws -> PracticeView {
        var body: [String: Any] = ["projectId": projectId, "set": set, "default": forNew, "confirm": confirmed]
        if let from { body["from"] = from }
        return try await mutate("api/practice/set", body)
    }

    /// What to ask before a change of one of MARVIN's rules that makes the
    /// review before a commit weaker; nil when it does not.
    func warning(projectId: String, change: [String: Any]) async throws -> String? {
        let data = try await post("api/practice/set", ["projectId": projectId, "change": change, "dryRun": true])
        return try JSONDecoder().decode(WarningResponse.self, from: data).warning
    }

    func changeWorking(projectId: String, change: [String: Any], confirmed: Bool) async throws -> PracticeView {
        try await mutate("api/practice/set", ["projectId": projectId, "change": change, "confirm": confirmed])
    }

    func createOwn(projectId: String, own: [String: Any]) async throws -> PracticeView {
        try await mutate("api/practice/rules", ["projectId": projectId, "own": own])
    }

    /// Cancelling the task ends the read in the engine too.
    func tryRule(projectId: String, own: [String: Any]? = nil, findingId: String? = nil) async throws -> PracticeTry {
        var body: [String: Any] = ["projectId": projectId]
        if let own { body["own"] = own }
        if let findingId { body["id"] = findingId }
        return try JSONDecoder().decode(PracticeTry.self, from: try await post("api/practice/try", body))
    }

    /// The project's file with and without the line. Nothing is written here.
    func projectLine(projectId: String, text: String, file: String?, remove: Bool) async throws -> PracticeLine {
        var body: [String: Any] = ["projectId": projectId, "text": text, "remove": remove]
        if let file { body["file"] = file }
        return try JSONDecoder().decode(PracticeLine.self, from: try await post("api/practice/project-line", body))
    }

    private struct FitResponse: Decodable { let fit: PracticeFit }
    private struct DraftResponse: Decodable { let ok: Bool; let error: String?; let message: String?; let rationale: String?; let costUsd: Double? }

    /// Phase 5 — dry by default; `apply` writes the weights.
    func fitWeights(apply: Bool) async throws -> PracticeFit {
        let data = try await post("api/practice/fit", ["apply": apply])
        return try JSONDecoder().decode(FitResponse.self, from: data).fit
    }

    /// Phase 4 — one read-only model call on the finding's aggregates.
    func draft(projectId: String, id: String) async throws -> PracticeDraft {
        let data = try await post("api/practice/draft", ["projectId": projectId, "id": id])
        let res = try JSONDecoder().decode(DraftResponse.self, from: data)
        guard res.ok, let message = res.message else { throw PracticeError.server(res.error ?? "no draft") }
        return PracticeDraft(message: message, rationale: res.rationale ?? "", costUsd: res.costUsd)
    }

    /// Cold start — copy a rule proven in another project into this one.
    func adopt(projectId: String, ruleId: String) async throws -> PracticeView {
        try await mutate("api/practice/rules", ["projectId": projectId, "adopt": ruleId])
    }

    func updateConfig(enabled: Bool? = nil, hour: Int? = nil, windowDays: Int? = nil) async throws -> PracticeConfig {
        var config: [String: Any] = [:]
        if let enabled { config["enabled"] = enabled }
        if let hour { config["hour"] = hour }
        if let windowDays { config["windowDays"] = windowDays }
        let data = try await post("api/practice", ["config": config])
        return try JSONDecoder().decode(ConfigResponse.self, from: data).config
    }

    // MARK: - Plumbing

    private func mutate(_ path: String, _ body: [String: Any]) async throws -> PracticeView {
        let data = try await post(path, body)
        let res = try JSONDecoder().decode(MutationResponse.self, from: data)
        guard res.ok, let view = res.view else {
            throw PracticeError.server(res.error ?? "request failed")
        }
        return view
    }

    private func post(_ path: String, _ body: [String: Any]) async throws -> Data {
        var req = URLRequest(url: baseURL.appendingPathComponent(path))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        // A run over a few hundred transcripts takes its time.
        req.timeoutInterval = 120
        let (data, response) = try await UserKey.send(req)
        try Self.check(response, data)
        return data
    }

    private static func check(_ response: URLResponse, _ data: Data) throws {
        guard let http = response as? HTTPURLResponse else { throw PracticeError.server("bad response") }
        guard (200..<300).contains(http.statusCode) else {
            if let question = PracticeConsent.question(status: http.statusCode, body: data) { throw PracticeError.asks(question) }
            let body = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
            throw PracticeError.server(body?["error"] as? String ?? "HTTP \(http.statusCode)")
        }
    }
}

enum PracticeError: LocalizedError {
    case server(String)
    /// Not done yet: it needs the user's yes to this.
    case asks(String)
    var errorDescription: String? {
        switch self {
        case .server(let message), .asks(let message): return message
        }
    }
}
