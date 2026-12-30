// SupervisorMerge — the standing merge authorisation as values (ADR-0134, plan [6.6]).
//
// The user may give a project ONE standing, expiring authorisation: finished tab
// branches merge into one named local branch, each behind a gate command the
// user approved. The RUNTIME merges; the supervisor can only hold a branch or
// undo its own hold. Nothing here is an act: the card is the consent (the
// user's click, ADR-0128), and the workspace reads the authorisation, shows it
// at all times, and offers the user's own revoke / release / check-again.
// Pure logic and wire types, pinned by assertions (ADR-0114).

import Foundation

// MARK: - Shared wire pieces

public struct SupervisorMergeHold: Decodable, Equatable, Sendable {
    public struct Window: Decodable, Equatable, Sendable {
        public let from: String
        public let to: String
        public init(from: String, to: String) { self.from = from; self.to = to }
    }
    public let pathGlob: String
    public let window: Window
    public init(pathGlob: String, window: Window) { self.pathGlob = pathGlob; self.window = window }
}

/// What the merge card shows (`item.queue.proposal` on a `merge` card): the target and the gate command in full.
public struct SupervisorMergeProposal: Decodable, Equatable, Sendable {
    public let target: String
    public let gate: String
    public let timeoutMs: Int
    public let holds: [SupervisorMergeHold]
    public let validForHours: Int
    public let timeZone: String
    /// ADR-0153 — what it asks for beside one test a branch; the script texts are in it too.
    public let options: SupervisorMergeOptions

    private enum CodingKeys: String, CodingKey { case target, gate, timeoutMs, holds, validForHours, timeZone }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        self.init(target: try c.decode(String.self, forKey: .target), gate: try c.decode(String.self, forKey: .gate),
                  timeoutMs: try c.decode(Int.self, forKey: .timeoutMs), holds: try c.decode([SupervisorMergeHold].self, forKey: .holds),
                  validForHours: try c.decode(Int.self, forKey: .validForHours), timeZone: try c.decode(String.self, forKey: .timeZone),
                  options: SupervisorMergeOptions(try SupervisorJSON(from: decoder)))
    }

    public init(target: String, gate: String, timeoutMs: Int, holds: [SupervisorMergeHold] = [], validForHours: Int, timeZone: String,
                options: SupervisorMergeOptions = .init()) {
        self.target = target; self.gate = gate; self.timeoutMs = timeoutMs; self.holds = holds
        self.validForHours = validForHours; self.timeZone = timeZone; self.options = options
    }
}

/// What a target may ask for beside its gate (ADR-0153): branches tested in groups, a command that finds the one at
/// fault, other lines, and scripts that settle a conflict.
public struct SupervisorMergeOptions: Equatable, Sendable {
    public struct Script: Equatable, Sendable, Identifiable {
        public let path: String
        public let files: [String]
        /// Its text as committed: what the click on the card is for.
        public let text: String?
        public var id: String { path }
        public init(path: String, files: [String], text: String? = nil) { self.path = path; self.files = files; self.text = text }
    }
    /// 1 is each branch alone.
    public var group: Int
    public var culprit: String
    /// Lines whose finished tabs go here too, and lines that are brought in.
    public var takes: [String]
    public var carries: [String]
    public var scripts: [Script]

    public init(group: Int = 1, culprit: String = "", takes: [String] = [], carries: [String] = [], scripts: [Script] = []) {
        self.group = group; self.culprit = culprit; self.takes = takes; self.carries = carries; self.scripts = scripts
    }
    init(_ j: SupervisorJSON) {
        self.init(group: j["group"].whole ?? 1, culprit: j["culprit"].words ?? "", takes: j["takes"].texts, carries: j["carries"].texts,
                  scripts: j["scripts"].list.compactMap { s in s["path"].words.map { Script(path: $0, files: s["files"].texts, text: s["text"].text) } })
    }
    /// What a target has now, so that a change of one thing keeps the others.
    public init(_ t: SupervisorMergeTarget) {
        self.init(group: t.group, culprit: t.culprit ?? "", takes: t.takes, carries: t.carries,
                  scripts: t.scripts.map { Script(path: $0.path, files: $0.files) })
    }
}

/// The authorisation a new card would end.
public struct SupervisorMergeReplaces: Decodable, Equatable, Sendable {
    public let target: String
    public let gate: String
    public init(target: String, gate: String) { self.target = target; self.gate = gate }
}

// MARK: - GET /api/supervisor/merge

public struct SupervisorMergeView: Decodable, Equatable, Sendable {
    public struct Authorisation: Decodable, Equatable, Sendable {
        public let target: String
        /// The text the user approved, in full.
        public let gate: String
        public let timeoutSeconds: Int
        public let holds: [SupervisorMergeHold]
        public let approvedAt: String
        public let expiresAt: String
        public let timeZone: String
        public let expired: Bool
        public init(target: String, gate: String, timeoutSeconds: Int, holds: [SupervisorMergeHold], approvedAt: String,
                    expiresAt: String, timeZone: String, expired: Bool) {
            self.target = target; self.gate = gate; self.timeoutSeconds = timeoutSeconds; self.holds = holds
            self.approvedAt = approvedAt; self.expiresAt = expiresAt; self.timeZone = timeZone; self.expired = expired
        }
    }
    public struct Ended: Decodable, Equatable, Sendable {
        /// `revoked` | `expired`.
        public let why: String
        public let at: String
        public let target: String
        public init(why: String, at: String, target: String) { self.why = why; self.at = at; self.target = target }
    }
    public struct BranchHold: Decodable, Equatable, Sendable {
        public let branch: String
        public let reason: String
        public let at: String
        /// Only `supervisor` holds exist; the user's release is the route's.
        public let by: String
    }
    public struct Branch: Decodable, Equatable, Sendable, Identifiable {
        public var id: String { branch }
        public let branch: String
        /// `merged` | `skipped` | `failed` | `waiting` | `running` | `held`; anything else is said as it is.
        public let status: String
        public let code: String
        public let reason: String
        public let at: String
        /// `clean` | `conflict` | `unknown`.
        public let prediction: String?
        public let gateExit: Int?
        public let commit: String?
        /// What was (or could not be) sent to the tab: the conflict list, the failing output's tail.
        public let report: String?
        /// `sent` | `recorded` (a closed tab cannot be messaged).
        public let reported: String?
        public let tab: String?
        /// ADR-0153 — which target it merges into; nil from an engine with one target.
        public let target: String?
        public init(branch: String, status: String, code: String, reason: String, at: String, prediction: String?,
                    gateExit: Int?, commit: String?, report: String?, reported: String?, tab: String?, target: String? = nil) {
            self.branch = branch; self.status = status; self.code = code; self.reason = reason; self.at = at
            self.prediction = prediction; self.gateExit = gateExit; self.commit = commit; self.report = report
            self.reported = reported; self.tab = tab; self.target = target
        }
    }
    public struct Running: Decodable, Equatable, Sendable {
        /// `predicting` | `merging` | `gate` | `advancing`.
        public let stage: String
        public let branch: String
        public let startedAt: String
    }

    public let authorisation: Authorisation?
    public let ended: Ended?
    public let holds: [BranchHold]
    public let branches: [Branch]
    public let running: Running?
    /// ADR-0153 — every target, the first one also in `authorisation`. From an engine with one target: that one.
    public let targets: [SupervisorMergeTarget]
    /// Branches the user put before all others.
    public let priority: [String]
    /// The engine can have several targets, groups, scripts and an order of the user's.
    public let knowsTargets: Bool

    private enum CodingKeys: String, CodingKey { case authorisation, authorisations, ended, holds, branches, running, priority }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        authorisation = try? c.decodeIfPresent(Authorisation.self, forKey: .authorisation)
        ended = try? c.decodeIfPresent(Ended.self, forKey: .ended)
        holds = (try? c.decode([BranchHold].self, forKey: .holds)) ?? []
        struct Lossy: Decodable {
            let branch: Branch?
            init(from decoder: Decoder) throws { branch = try? Branch(from: decoder) }
        }
        branches = ((try? c.decode([Lossy].self, forKey: .branches)) ?? []).compactMap(\.branch)
        running = try? c.decodeIfPresent(Running.self, forKey: .running)
        let many = SupervisorMergeTarget.list((try? c.decode(SupervisorJSON.self, forKey: .authorisations)) ?? .null)
        let one = (try? c.decode(SupervisorJSON.self, forKey: .authorisation)).flatMap(SupervisorMergeTarget.init)
        targets = many.isEmpty ? [one].compactMap { $0 } : many
        knowsTargets = c.contains(.authorisations)
        priority = ((try? c.decode(SupervisorJSON.self, forKey: .priority)) ?? .null).list.compactMap { $0["branch"].words }
    }

    public init(authorisation: Authorisation? = nil, ended: Ended? = nil, holds: [BranchHold] = [],
                branches: [Branch] = [], running: Running? = nil, targets: [SupervisorMergeTarget] = [], priority: [String] = [],
                knowsTargets: Bool = false) {
        self.authorisation = authorisation; self.ended = ended; self.holds = holds
        self.branches = branches; self.running = running; self.targets = targets; self.priority = priority
        self.knowsTargets = knowsTargets
    }

    /// The targets as the page shows them: one that fails its own test first.
    public var blocks: [SupervisorMergeTarget] { targets.filter { $0.red != nil } + targets.filter { $0.red == nil } }

    /// The branches that merge into this target. With one target it has them all.
    public func branches(of target: String) -> [Branch] {
        branches.filter { $0.target == target || ($0.target == nil && targets.count == 1) }
    }
    /// The branches of no target that stands.
    public var loose: [Branch] {
        let shown = Set(targets.flatMap { branches(of: $0.target).map(\.id) })
        return branches.filter { !shown.contains($0.id) }
    }

    public static func decode(_ data: Data) -> SupervisorMergeView? {
        try? JSONDecoder().decode(SupervisorMergeView.self, from: data)
    }
}

// MARK: - What the workspace says

public enum SupervisorMergePresentation {
    public static let maxValidDays = 14
    public static let minTimeoutMinutes = 1
    public static let maxTimeoutMinutes = 240
    public static let defaultTimeoutMinutes = 90
    public static let defaultValidDays = 7
    public static let maxGateChars = 1000

    public enum Tone: Equatable, Sendable { case neutral, active, held, needsYou, done }

    public struct RowState: Equatable, Sendable {
        public let label: String
        public let tone: Tone
        public let reason: String
    }

    /// One branch's state in words; the reason is the pass's own, shown whole.
    public static func rowState(_ b: SupervisorMergeView.Branch) -> RowState {
        let why = SupervisorLabels.why(b.code, b.reason) ?? ""
        switch b.status {
        case "merged": return RowState(label: "Merged", tone: .done, reason: why)
        case "failed": return RowState(label: "Failed", tone: .needsYou, reason: why)
        case "held": return RowState(label: "Held", tone: .held, reason: why)
        case "waiting": return RowState(label: "Waiting", tone: .held, reason: why)
        case "running": return RowState(label: "Running", tone: .active, reason: why)
        case "skipped": return RowState(label: "Skipped", tone: .neutral, reason: why)
        default: return RowState(label: SupervisorLabels.readable(b.status), tone: .neutral, reason: why)
        }
    }

    /// The short name of the reason, unless the state says the same.
    public static func chip(_ b: SupervisorMergeView.Branch) -> String? {
        SupervisorLabels.refusal(b.code).flatMap { $0 == rowState(b).label ? nil : $0 }
    }

    /// Who placed a branch hold and why — the supervisor's holds are the only ones that exist, and they say so.
    public static func holdLine(_ h: SupervisorMergeView.BranchHold) -> String {
        "\(h.branch) — held by the \(h.by): \(h.reason)"
    }

    /// "scripts/gate/** only 21:00–07:00 (Europe/Bucharest)".
    public static func ruleLine(_ h: SupervisorMergeHold, timeZone: String) -> String {
        let zone = timeZone.isEmpty ? "local time" : timeZone
        return "\(h.pathGlob) only \(h.window.from)–\(h.window.to) (\(zone))"
    }

    /// What the pass is doing now, or nil.
    public static func runningLine(_ r: SupervisorMergeView.Running, now: Date = Date()) -> String {
        let stage: String
        switch r.stage {
        case "predicting": stage = "Checking"
        case "merging": stage = "Merging"
        case "gate": stage = "Gate running on"
        case "advancing": stage = "Moving the target to"
        default: stage = "Working on"
        }
        let since = SupervisorMergePresentation.date(r.startedAt).map { elapsed(from: $0, to: now) }
        return since.map { "\(stage) \(r.branch) · \($0)" } ?? "\(stage) \(r.branch)"
    }

    /// The one line shown at all times: on / off / how it ended, and when it expires.
    public static func statusLine(_ v: SupervisorMergeView?, now: Date = Date()) -> String {
        guard let v else { return "Standing merge: reading…" }
        if let a = v.authorisation {
            if let not = v.targets.first(where: { $0.target == a.target && $0.refused != nil }) { return "Standing merge into \(not.target): no longer counts — nothing merges until you approve it again" }
            if a.expired { return "Standing merge into \(a.target): expired — nothing merges until you approve a new one" }
            return "Standing merge into \(a.target) · \(expiryText(a.expiresAt, now: now))"
        }
        if let e = v.ended {
            return "Standing merge into \(e.target): \(e.why == "expired" ? "expired" : "revoked") — nothing merges without your click"
        }
        return "Standing merge: off — nothing merges without your click"
    }

    /// The line above the inspector: `statusLine` for one target, their number for more.
    public static func stripLine(_ v: SupervisorMergeView?, now: Date = Date()) -> String {
        guard let v, v.targets.count > 1 else { return statusLine(v, now: now) }
        let head = "Standing merge into \(v.targets.count) branches"
        if let red = v.blocks.first, red.red != nil { return "\(head) · \(red.target) fails its own test" }
        if let not = v.targets.first(where: { $0.refused != nil }) { return "\(head) · \(not.target) no longer counts" }
        if let over = v.targets.first(where: \.expired) { return "\(head) · \(over.target) expired" }
        guard let next = v.targets.compactMap(\.expiresAt).min() else { return head }
        return "\(head) · the first \(expiryText(next, now: now))"
    }

    /// Under the name of a target: until when it stands, or why nothing merges by it.
    public static func targetLine(_ t: SupervisorMergeTarget, now: Date = Date()) -> String {
        if let why = t.refused { return "No longer counts: \(why). Nothing merges until you approve it again." }
        if t.expired { return "Expired. Nothing merges until you approve it again." }
        return SupervisorDates.until(t.expiresAt, now: now).capitalizedStart
    }

    /// Revoke ends them all. With more than one, that is asked first and names each.
    public static func revokeQuestion(_ v: SupervisorMergeView) -> String? {
        guard v.targets.count > 1, let last = v.targets.last else { return nil }
        return "End the standing merge into \(v.targets.dropLast().map(\.target).joined(separator: ", ")) and \(last.target)?"
    }

    public static func groupLine(_ n: Int) -> String {
        n <= 1 ? "Each branch is tested alone." : "Up to \(n) branches are tested together."
    }
    public static func takesLine(_ lines: [String]) -> String { "Also takes the finished tabs cut from \(lines.joined(separator: ", "))." }
    public static func carriesLine(_ lines: [String], into target: String) -> String { "Brings \(lines.joined(separator: ", ")) into \(target) too." }
    public static func scriptLine(_ path: String, files: [String]) -> String {
        "When a conflict touches only \(files.joined(separator: ", ")), runs \(path) to settle it."
    }

    public static func expiryText(_ iso: String, now: Date = Date()) -> String {
        guard let d = date(iso) else { return "expires \(iso)" }
        let secs = Int(d.timeIntervalSince(now))
        if secs <= 0 { return "expired" }
        if secs >= 2 * 86_400 { return "expires in \(secs / 86_400) days" }
        if secs >= 3_600 { return "expires in \(secs / 3_600) h" }
        return "expires in \(max(1, secs / 60)) min"
    }

    /// The first branch waiting on the user's own checkout, so the workspace can say so in words and offer "Check again".
    public static func waitingForCheckout(_ v: SupervisorMergeView) -> SupervisorMergeView.Branch? {
        v.branches.first { $0.status == "waiting" && $0.code == "checkout-busy" }
    }

    public static func summary(_ v: SupervisorMergeView) -> String {
        let merged = v.branches.filter { $0.status == "merged" }.count
        let waiting = v.branches.filter { $0.status == "waiting" || $0.status == "held" }.count
        let failed = v.branches.filter { $0.status == "failed" }.count
        var parts = ["\(merged) merged"]
        if waiting > 0 { parts.append("\(waiting) waiting or held") }
        if failed > 0 { parts.append("\(failed) failed") }
        return parts.joined(separator: " · ")
    }

    /// "exit 3 · commit a1b2c3d · predicted clean" — the facts the ledger carries, per branch.
    public static func factsLine(_ b: SupervisorMergeView.Branch) -> String {
        var parts: [String] = []
        if let p = b.prediction { parts.append("predicted \(p)") }
        if let g = b.gateExit { parts.append("gate exit \(g)") }
        if let c = b.commit { parts.append("commit \(c.prefix(10))") }
        if let t = b.tab { parts.append(t) }
        if let r = b.reported { parts.append(r == "sent" ? "sent to the tab" : "recorded here — the tab could not be messaged") }
        return parts.joined(separator: " · ")
    }

    static func date(_ iso: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: iso) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: iso)
    }

    static func elapsed(from: Date, to: Date) -> String {
        let s = max(0, Int(to.timeIntervalSince(from)))
        if s >= 3_600 { return "\(s / 3_600) h \((s % 3_600) / 60) min" }
        if s >= 60 { return "\(s / 60) min" }
        return "\(s) s"
    }

    // MARK: The card

    /// The card's lines: nothing is summarised, because that exact text is what the user approves.
    public static func cardLines(_ p: SupervisorMergeProposal, replaces: SupervisorMergeReplaces?) -> [String] {
        var out = [
            "Merge finished tab branches into \(p.target) — a local branch, never pushed, tagged or sent as a merge request.",
            "Each branch merges in a scratch copy first, and \(p.target) moves only if the gate command exits 0 within \(p.timeoutMs / 60_000) minutes.",
            "The gate command runs in that copy, so it runs the tests and scripts of the branch, which the branch may have changed.",
            "Valid for \(validText(hours: p.validForHours)) from your click; you can revoke it at any time.",
        ]
        for h in p.holds { out.append("Hold: \(ruleLine(h, timeZone: p.timeZone))") }
        let o = p.options
        if o.group > 1 { out.append(groupLine(o.group)) }
        if !o.takes.isEmpty { out.append(takesLine(o.takes)) }
        if !o.carries.isEmpty { out.append(carriesLine(o.carries, into: p.target)) }
        for s in o.scripts { out.append(scriptLine(s.path, files: s.files)) }
        if let r = replaces { out.append("Replaces the authorisation into \(r.target) that runs: \(r.gate)") }
        return out
    }

    /// The terms on the card, and what the click leaves as it is.
    public static func cardLines(_ card: SupervisorQueueCard) -> [String] {
        guard let p = card.proposal else { return [] }
        let beside = card.beside
        return cardLines(p, replaces: card.replaces)
            + (beside.isEmpty ? [] : [beside.count == 1 ? "Your merge into \(beside[0]) stays as it is." : "Your merges into \(beside.joined(separator: " and ")) stay as they are."])
    }

    /// Each text the click is for, exactly.
    public static func cardParts(_ card: SupervisorQueueCard) -> [SupervisorActPart] {
        guard let p = card.proposal else { return [] }
        return [SupervisorActPart("The test, exactly", p.gate, isCode: true)]
            + (p.options.culprit.isEmpty ? [] : [SupervisorActPart("The command that names a branch when a group fails", p.options.culprit, isCode: true)])
            + p.options.scripts.compactMap { s in s.text.map { SupervisorActPart("The text of \(s.path), as committed", $0, isCode: true) } }
    }

    /// Scripts whose text is not on the card. The click would be for a text nobody saw.
    public static func untold(_ card: SupervisorQueueCard) -> [String] {
        card.proposal?.options.scripts.filter { $0.text == nil }.map(\.path) ?? []
    }

    public static func validText(hours: Int) -> String {
        hours % 24 == 0 ? "\(hours / 24) day\(hours / 24 == 1 ? "" : "s")" : "\(hours) hours"
    }

    // MARK: The form

    public struct HoldParse: Equatable, Sendable {
        public let holds: [SupervisorMergeHold]
        public let error: String?
    }

    /// One rule per line: `scripts/gate/** | 21:00-07:00`. A bad line is named, nothing is guessed.
    public static func parseHolds(_ text: String) -> HoldParse {
        var holds: [SupervisorMergeHold] = []
        for (i, raw) in text.split(separator: "\n", omittingEmptySubsequences: true).enumerated() {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }
            let halves = line.split(separator: "|", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            guard halves.count == 2, !halves[0].isEmpty else { return HoldParse(holds: [], error: "Line \(i + 1): write a path pattern, a bar, then a window like 21:00-07:00.") }
            let times = halves[1].split(separator: "-").map { $0.trimmingCharacters(in: .whitespaces) }
            guard times.count == 2, isClock(times[0]), isClock(times[1]), times[0] != times[1] else {
                return HoldParse(holds: [], error: "Line \(i + 1): the window is two different times like 21:00-07:00.")
            }
            holds.append(SupervisorMergeHold(pathGlob: halves[0], window: .init(from: times[0], to: times[1])))
        }
        return HoldParse(holds: holds, error: nil)
    }

    public struct ScriptParse: Equatable, Sendable {
        public let scripts: [SupervisorMergeOptions.Script]
        public let error: String?
    }

    public static let maxGroup = 20
    static let maxScripts = 5
    static let maxScriptFiles = 20

    /// One script per line: `tools/fix-log.sh | CHANGELOG.md, docs/log/**`.
    public static func parseScripts(_ text: String) -> ScriptParse {
        var scripts: [SupervisorMergeOptions.Script] = []
        for (i, raw) in text.split(separator: "\n", omittingEmptySubsequences: true).enumerated() {
            let line = raw.trimmingCharacters(in: .whitespaces)
            if line.isEmpty { continue }
            let halves = line.split(separator: "|", maxSplits: 1).map { $0.trimmingCharacters(in: .whitespaces) }
            let files = halves.count == 2 ? names(halves[1]) : []
            guard let path = halves.first, !path.isEmpty, !files.isEmpty else {
                return ScriptParse(scripts: [], error: "Line \(i + 1): write a script, a bar, then the files it may settle.")
            }
            if files.count > maxScriptFiles { return ScriptParse(scripts: [], error: "Line \(i + 1): at most \(maxScriptFiles) files.") }
            scripts.append(.init(path: path, files: files))
        }
        return scripts.count > maxScripts ? ScriptParse(scripts: [], error: "At most \(maxScripts) scripts.") : ScriptParse(scripts: scripts, error: nil)
    }
    public static func scriptsText(_ scripts: [SupervisorMergeOptions.Script]) -> String {
        scripts.map { "\($0.path) | \($0.files.joined(separator: ", "))" }.joined(separator: "\n")
    }

    /// "next, fixes" → two names.
    public static func names(_ text: String) -> [String] {
        text.split(separator: ",").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
    }
    /// Why these lines of work cannot be named, or nil.
    public static func namesProblem(_ text: String, target: String) -> String? {
        let all = names(text)
        if all.contains(where: { $0.hasPrefix("marvin/") }) { return "Name other lines of work, not one of MARVIN's own marvin/ branches." }
        return all.contains(target.trimmingCharacters(in: .whitespacesAndNewlines)) ? "Name other lines of work, not the target itself." : nil
    }

    static func isClock(_ s: String) -> Bool {
        let p = s.split(separator: ":")
        guard p.count == 2, p[0].count == 2, p[1].count == 2, let h = Int(p[0]), let m = Int(p[1]) else { return false }
        return (0...23).contains(h) && (0...59).contains(m)
    }

    /// Why the form cannot raise a card yet, or nil.
    public static func formError(target: String, gate: String, validDays: Int, timeoutMinutes: Int) -> String? {
        let t = target.trimmingCharacters(in: .whitespacesAndNewlines)
        if t.isEmpty { return "Name the branch to merge into." }
        if t.hasPrefix("marvin/") { return "Merge into your integration branch, not one of MARVIN's own marvin/ branches." }
        let g = gate.trimmingCharacters(in: .whitespacesAndNewlines)
        if g.isEmpty { return "Write the gate command." }
        if g.count > maxGateChars { return "The gate command is at most \(maxGateChars) characters." }
        if !(1...maxValidDays).contains(validDays) { return "Valid for 1 to \(maxValidDays) days." }
        if !(minTimeoutMinutes...maxTimeoutMinutes).contains(timeoutMinutes) { return "The gate's time limit is \(minTimeoutMinutes) to \(maxTimeoutMinutes) minutes." }
        return nil
    }

    // MARK: Request bodies — the user's own acts; the approval is the inbox card's click

    /// Raises the card that shows the target and the gate in full; it authorises nothing until that card is clicked.
    public static func proposeBody(projectId: String, target: String, gate: String, validDays: Int, timeoutMinutes: Int, holds: [SupervisorMergeHold],
                                   options: SupervisorMergeOptions = .init()) -> [String: Any] {
        var out: [String: Any] = [
            "projectId": projectId, "action": "propose",
            "target": target.trimmingCharacters(in: .whitespacesAndNewlines),
            "gate": gate.trimmingCharacters(in: .whitespacesAndNewlines),
            "validForHours": min(maxValidDays, max(1, validDays)) * 24,
            "timeoutSeconds": min(maxTimeoutMinutes, max(minTimeoutMinutes, timeoutMinutes)) * 60,
            "holds": holds.map { ["pathGlob": $0.pathGlob, "window": ["from": $0.window.from, "to": $0.window.to]] as [String: Any] },
        ]
        // Only what is asked for: without it one branch goes behind one test.
        if options.group > 1 { out["group"] = min(maxGroup, options.group) }
        let culprit = options.culprit.trimmingCharacters(in: .whitespacesAndNewlines)
        if !culprit.isEmpty { out["culprit"] = culprit }
        if !options.takes.isEmpty { out["takes"] = options.takes }
        if !options.carries.isEmpty { out["carries"] = options.carries }
        if !options.scripts.isEmpty { out["scripts"] = options.scripts.map { ["path": $0.path, "files": $0.files] as [String: Any] } }
        return out
    }
    /// Without a target it ends them all.
    public static func revokeBody(projectId: String, target: String? = nil) -> [String: Any] {
        ["projectId": projectId, "action": "revoke"].merging(target.map { ["target": $0] } ?? [:]) { a, _ in a }
    }
    /// Puts a branch before all others, or back in its place.
    public static func priorityBody(projectId: String, branch: String, on: Bool) -> [String: Any] {
        ["projectId": projectId, "action": "priority", "branch": branch, "on": on]
    }
    public static func releaseHoldBody(projectId: String, branch: String) -> [String: Any] { ["projectId": projectId, "action": "release-hold", "branch": branch] }
    public static func retryBody(projectId: String) -> [String: Any] { ["projectId": projectId, "action": "retry"] }
}
