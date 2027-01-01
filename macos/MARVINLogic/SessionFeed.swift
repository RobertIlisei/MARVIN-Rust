// SessionFeed — the wire shapes of the project-wide session feed (ADR-0107).
//
// `GET /api/chat/announce` carries five events for every session of a
// project — turn.registered, turn.ended, confirm.pending, confirm.resolved,
// session.tree — and `GET /api/sessions/watch` returns the cold-start rows.
// Decoding lives here, in MARVINLogic, so the frame → event mapping is
// pinned by tests instead of by hoping; the app's `ChatService` only pumps
// bytes into `SessionFeedEvent.decode`.
//
// Mirrors `ProjectEvent` and `SessionWatchRow` in the sidecar's
// `turn-registry.ts` / `session-watch.ts`. Every field the client does not
// strictly need is optional, so a sidecar one version ahead or behind never
// makes the whole feed undecodable.

import Foundation

public enum SessionMode: String, Codable, Sendable, Equatable {
    case worktree
    case shared
}

public enum TurnOutcome: String, Codable, Sendable, Equatable {
    case completed
    case error
    case cancelled
}

/// The tree a session runs in, as the sidecar reports it.
public struct SessionTreeWire: Codable, Equatable, Sendable {
    public let mode: SessionMode
    public let slug: String?
    public let path: String?
    public let branch: String?
    public let base: String?
    /// Branch HEAD was on when the worktree was cut — what `base` is a sha of.
    public let baseRef: String?
    public let lane: [String]?
    /// False when the sidecar found the checkout gone from disk; absent from older sidecars.
    public let present: Bool?

    public init(mode: SessionMode, slug: String? = nil, path: String? = nil, branch: String? = nil,
                base: String? = nil, baseRef: String? = nil, lane: [String]? = nil, present: Bool? = nil) {
        self.present = present
        self.mode = mode
        self.slug = slug
        self.path = path
        self.branch = branch
        self.base = base
        self.baseRef = baseRef
        self.lane = lane
    }
}

/// The rule behind a waiting card (`Rule` in `rust/turns/src/confirms.rs`), in plain words.
public enum ConfirmRule {
    /// An ordinary permission: its own reason says enough.
    public static let ordinary = "gated"

    /// Nil for a rule of a newer engine: then its own reason has to do.
    public static func words(_ rule: String) -> String? { all[rule] }

    private static let all = [
        "gated": "This tab asks before it acts.",
        "ask-user-question": "The tab has a question for you.",
        "shared-tree": "This changes the folder that another tab works in too.",
        "metered-ci": "This costs CI minutes.",
        "lane": "This writes outside the part of the folder that the tab was given.",
        "session-worktree": "This reaches outside the tab's own folder.",
        "supervisor-touched": "The supervisor had a part in this turn, so only you can allow it.",
        "discard": "This throws work away.",
        "worktree-merge": "This merges work that is not the tab's own.",
        "unknown-tool": "MARVIN does not know this tool.",
    ]
}

public struct PendingConfirmInfo: Decodable, Equatable, Sendable {
    public let turnId: String
    public let toolUseId: String
    public let toolName: String
    public let since: String?
    /// ADR-0112 — one line of what is asked, so a Needs-you row can answer inline.
    public let excerpt: String?
    /// Whether `excerpt` is the whole act. Only the engine can tell: it folds lines and leaves out other input.
    public let whole: Bool?
    /// The rule that asks (`ConfirmRule`).
    public let raisedBy: String?
    public let reason: String?
    /// ADR-0127 §5 — only the user may resolve it (a supervisor-touched turn).
    public let userOnly: Bool?
    /// The category of mandate under which the supervisor is given the card. nil: only the user gets it.
    public let handedAs: String?
    /// ADR-0127 brief §6.4 — the supervisor's shadow proposal, blind until revealed.
    /// Absent when the supervisor is off.
    public let supervisorProposal: SupervisorProposalWire?
    public let proposalRevealed: Bool?

    /// The tool in plain words. `userOnly: false` also says that no other server borrowed a name of MARVIN's.
    public var toolLabel: String { ToolLabel.plain(toolName, foreign: userOnly != false) }

    /// Whether the row shows all that one click would allow. An engine that does not say it has not said yes.
    public var showsAll: Bool { whole == true && excerpt?.isEmpty == false }

    /// Why it waits: the rule in plain words, then the engine's own reason.
    public var why: [String] {
        let own = [reason].compactMap { $0 }.filter { !$0.isEmpty }
        guard let raisedBy, raisedBy != ConfirmRule.ordinary else { return own }
        if let words = ConfirmRule.words(raisedBy) { return [words] + own }
        return own.isEmpty ? ["The rule “\(SupervisorLabels.readable(raisedBy))” asks. This version of the app does not know it."] : own
    }

    public init(turnId: String, toolUseId: String, toolName: String, since: String? = nil,
                excerpt: String? = nil, whole: Bool? = nil, raisedBy: String? = nil, reason: String? = nil, userOnly: Bool? = nil, handedAs: String? = nil,
                supervisorProposal: SupervisorProposalWire? = nil, proposalRevealed: Bool? = nil) {
        self.turnId = turnId
        self.toolUseId = toolUseId
        self.toolName = toolName
        self.since = since
        self.excerpt = excerpt
        self.whole = whole
        self.raisedBy = raisedBy
        self.reason = reason
        self.userOnly = userOnly
        self.handedAs = handedAs
        self.supervisorProposal = supervisorProposal
        self.proposalRevealed = proposalRevealed
    }
}

public struct SessionDiffSummary: Codable, Equatable, Sendable {
    public let added: Int
    public let removed: Int
    public let files: Int
    public let untracked: Int?

    public init(added: Int, removed: Int, files: Int, untracked: Int? = nil) {
        self.added = added
        self.removed = removed
        self.files = files
        self.untracked = untracked
    }
}

public struct SessionPlanProgress: Codable, Equatable, Sendable {
    public let done: Int
    public let total: Int
    /// ADR-0124 — steps neither done nor superseded. nil from an older sidecar.
    public let open: Int?
    /// ADR-0116 watermark: the last `TodoWrite` the sidecar joined into the spine.
    public let lastTodoAt: String?
    /// ADR-0124 — the sidecar seeded this plan from the tab's brief.
    public let seeded: Bool?
    public init(done: Int, total: Int, open: Int? = nil, lastTodoAt: String? = nil, seeded: Bool? = nil) {
        self.done = done; self.total = total; self.open = open; self.lastTodoAt = lastTodoAt; self.seeded = seeded
    }

    /// Minutes after which an open plan whose list has not moved reads as stale.
    public static let staleAfterSeconds: TimeInterval = 30 * 60

    /// True when steps are open, the list last moved `staleAfterSeconds` ago or
    /// more, and the session has worked since (`lastActivity` after the
    /// watermark) — an idle tab with an old list is resting, not stale.
    public func isStale(now: Date, lastActivity: Date?) -> Bool {
        guard (open ?? (total - done)) > 0, let at = lastTodoAt, let d = SessionLedger.parseISO(at),
              let active = lastActivity, active > d else { return false }
        return now.timeIntervalSince(d) >= Self.staleAfterSeconds
    }

}

/// ADR-0124 — graph calls vs source reads for one session (`graphUsage` on a watch row).
public struct SessionGraphUsage: Codable, Equatable, Sendable {
    public let graphCalls: Int
    public let fileReads: Int
    public let bashReads: Int
    /// (fileReads + bashReads) per graph call; nil before the first graph call.
    public let ratio: Double?
    public init(graphCalls: Int, fileReads: Int, bashReads: Int, ratio: Double?) {
        self.graphCalls = graphCalls; self.fileReads = fileReads; self.bashReads = bashReads; self.ratio = ratio
    }
}

/// ADR-0138 — the skills a session's brief named, which ran, which did not (`skills` on a watch row).
public struct SessionSkills: Codable, Equatable, Sendable {
    public let required: [String]
    public let used: [String]
    public let missing: [String]
    /// The start skills the brief (or the project) marked to run before the first change; nil on an older sidecar.
    public let first: [String]?
    public init(required: [String], used: [String], missing: [String], first: [String]? = nil) {
        self.required = required; self.used = used; self.missing = missing; self.first = first
    }
}

/// What a session's live turn is doing now (ADR-0107 addendum). The same
/// three states the brain renders; `tool` carries the tool's name.
public enum SessionActivityState: String, Codable, Sendable, Equatable {
    case thinking
    case writing
    case tool
}

/// One live event from the project feed.
public enum SessionFeedEvent: Equatable, Sendable {
    case registered(sessionId: String, turnId: String, kind: String?, startedAt: Double)
    case ended(sessionId: String, turnId: String, outcome: TurnOutcome, costUsd: Double?)
    case confirmPending(sessionId: String, card: PendingConfirmInfo)
    /// `answeredBy` (milestone 4 of ADR-0127): `user` or `supervisor`; nil on a
    /// timeout, an unwind, or a sidecar that predates it.
    case confirmResolved(sessionId: String, turnId: String, toolUseId: String, answeredBy: String? = nil, decision: String? = nil)
    case tree(sessionId: String, tree: SessionTreeWire)
    case activity(sessionId: String, turnId: String, state: SessionActivityState, tool: String?)
    /// ADR-0127 M6 — the tab's posture changed through the API; re-read its
    /// watch row and adopt it (ADR-0108 amendment).
    case posture(sessionId: String, revision: Int, source: String)
    /// ADR-0022 — the band or the compacting of the tab's context changed.
    case context(sessionId: String, load: SessionContextLoad)
    /// The stream attached (`announce.attached`, sent first on connect). Says
    /// nothing about any session: the registry reads it as "the feed is up",
    /// so an all-idle project is not shown as reconnecting; the ledger ignores it.
    case attached

    private struct Registered: Decodable {
        let marvinSessionId: String; let turnId: String; let kind: String?; let startedAt: Double
    }
    private struct Ended: Decodable {
        let marvinSessionId: String; let turnId: String; let outcome: String
        let cancelled: Bool?; let costUsd: Double?
    }
    private struct Pending: Decodable {
        let marvinSessionId: String; let turnId: String; let toolUseId: String; let toolName: String
    }
    private struct Resolved: Decodable {
        let marvinSessionId: String; let turnId: String; let toolUseId: String; let answeredBy: String?; let decision: String?
    }
    private struct Tree: Decodable {
        let marvinSessionId: String; let tree: SessionTreeWire
    }
    private struct Activity: Decodable {
        let marvinSessionId: String; let turnId: String; let state: SessionActivityState; let tool: String?
    }
    private struct Posture: Decodable {
        let marvinSessionId: String; let postureRevision: Int; let postureSource: String
    }
    private struct Context: Decodable { let marvinSessionId: String; let context: SessionContextLoad }

    /// Decode one SSE frame. nil = not a feed event (heartbeats, an unknown name) or malformed data. Never throws: a bad
    /// frame must not tear down a stream that every other tab depends on.
    public static func decode(name: String, data: Data) -> SessionFeedEvent? {
        let d = JSONDecoder()
        switch name {
        case "announce.attached":
            return .attached
        case "turn.registered":
            guard let r = try? d.decode(Registered.self, from: data) else { return nil }
            return .registered(sessionId: r.marvinSessionId, turnId: r.turnId, kind: r.kind, startedAt: r.startedAt)
        case "turn.ended":
            guard let e = try? d.decode(Ended.self, from: data) else { return nil }
            let outcome: TurnOutcome = e.cancelled == true ? .cancelled : (e.outcome == "completed" ? .completed : .error)
            return .ended(sessionId: e.marvinSessionId, turnId: e.turnId, outcome: outcome, costUsd: e.costUsd)
        case "confirm.pending":
            guard let p = try? d.decode(Pending.self, from: data) else { return nil }
            // The event is the row of the snapshot. One that cannot be read whole still says that a card waits.
            let card = (try? d.decode(PendingConfirmInfo.self, from: data)) ?? PendingConfirmInfo(turnId: p.turnId, toolUseId: p.toolUseId, toolName: p.toolName)
            return .confirmPending(sessionId: p.marvinSessionId, card: card)
        case "confirm.resolved":
            guard let r = try? d.decode(Resolved.self, from: data) else { return nil }
            return .confirmResolved(sessionId: r.marvinSessionId, turnId: r.turnId, toolUseId: r.toolUseId, answeredBy: r.answeredBy, decision: r.decision)
        case "session.tree":
            guard let t = try? d.decode(Tree.self, from: data) else { return nil }
            return .tree(sessionId: t.marvinSessionId, tree: t.tree)
        case "session.activity":
            guard let a = try? d.decode(Activity.self, from: data) else { return nil }
            return .activity(sessionId: a.marvinSessionId, turnId: a.turnId, state: a.state, tool: a.tool)
        case "session.posture":
            guard let p = try? d.decode(Posture.self, from: data) else { return nil }
            return .posture(sessionId: p.marvinSessionId, revision: p.postureRevision, source: p.postureSource)
        case "session.context":
            guard let c = try? d.decode(Context.self, from: data) else { return nil }
            return .context(sessionId: c.marvinSessionId, load: c.context)
        default:
            return nil
        }
    }

    /// "" for `.attached`, which belongs to no session.
    public var sessionId: String {
        switch self {
        case .attached:
            return ""
        case .registered(let s, _, _, _), .ended(let s, _, _, _), .confirmPending(let s, _),
             .confirmResolved(let s, _, _, _, _), .tree(let s, _), .activity(let s, _, _, _),
             .posture(let s, _, _), .context(let s, _):
            return s
        }
    }
}

/// One row of `GET /api/sessions/watch`.
public struct SessionWatchRowWire: Decodable, Equatable, Sendable {
    public struct Turn: Decodable, Equatable, Sendable {
        public let turnId: String
        public let kind: String?
        public let startedAt: String?
        public let mutated: Bool?
    }
    public struct Tree: Decodable, Equatable, Sendable {
        public let mode: SessionMode
        public let slug: String?
        public let path: String?
        public let branch: String?
        public let base: String?
        public let baseRef: String?
        public let lane: [String]?
        public let cwd: String?
        public let currentBranch: String?
        public let present: Bool?
        public var wire: SessionTreeWire {
            SessionTreeWire(mode: mode, slug: slug, path: path, branch: branch, base: base, baseRef: baseRef, lane: lane)
        }
    }
    public struct LastTurn: Decodable, Equatable, Sendable {
        public let turnId: String
        public let startedAt: String?
        public let endedAt: String?
        public let outcome: String?
        public let error: String?
        /// ADR-0130 — `scope-met` when the turn closed scope-met; nil from an older sidecar.
        public let marker: String?
    }
    /// ADR-0130 — what a session waits on: its own background job or wakeup.
    public struct WaitingOn: Decodable, Equatable, Sendable {
        public let kind: String
        public let label: String?
        /// This wait's own start. Restarts whenever the tab re-arms a job or wakeup.
        public let since: String?
        /// ADR-0130 — when the tab began to wait: `since`, or the end of its last turn when that came
        /// later. nil from an older sidecar: fall back to `since`.
        public let waitingSince: String?
        /// ADR-0130 addendum — how many background jobs plus own wakeups the tab waits on now. nil from an older sidecar.
        public let jobs: Int?
        /// ADR-0130 addendum — a structural reason for the wait; today only `restart` (boot recovery re-queued it). nil otherwise.
        public let cause: String?
        public init(kind: String, label: String? = nil, since: String? = nil,
                    waitingSince: String? = nil, jobs: Int? = nil, cause: String? = nil) {
            self.kind = kind; self.label = label; self.since = since
            self.waitingSince = waitingSince; self.jobs = jobs; self.cause = cause
        }
    }
    /// ADR-0130 — why a stopped session needs the user: its last turn ended on a
    /// question in prose (`prose-question`), or it stopped at the limit of automatic
    /// turns (`chain-cap`, whose `reason` is `refused`, `limit` or `dropped`).
    /// `since` identifies the item.
    public struct Attention: Decodable, Equatable, Sendable {
        public let kind: String
        public let excerpt: String
        public let since: String?
        public let reason: String?
        public init(kind: String, excerpt: String, since: String? = nil, reason: String? = nil) {
            self.kind = kind; self.excerpt = excerpt; self.since = since; self.reason = reason
        }
    }
    public struct Cost: Decodable, Equatable, Sendable {
        public let turns: Int
        public let costUsd: Double
    }
    public struct Activity: Decodable, Equatable, Sendable {
        public let state: SessionActivityState
        public let tool: String?
        public let turnId: String?
    }
    /// ADR-0111 — the sidecar's derived state of the tab's worktree.
    public struct Worktree: Decodable, Equatable, Sendable {
        public let slug: String
        public let branch: String
        public let state: String
        public let commits: Int
        public let dirty: Bool
        public let base: String?
        public let behind: Int?
        public let closed: Bool?
        public let mergedInto: String?
        /// The main checkout's current branch — what a merge lands on. Never the tab's own branch.
        public let target: String?
        /// Why the engine cannot say whether it is merged already, in its words.
        public let mergeNote: String?
        public init(slug: String, branch: String, state: String, commits: Int, dirty: Bool,
                    base: String? = nil, behind: Int? = nil, closed: Bool? = nil, mergedInto: String? = nil,
                    target: String? = nil, mergeNote: String? = nil) {
            self.slug = slug; self.branch = branch; self.state = state; self.commits = commits; self.dirty = dirty
            self.base = base; self.behind = behind; self.closed = closed; self.mergedInto = mergedInto
            self.target = target; self.mergeNote = mergeNote
        }
    }

    public let marvinSessionId: String
    public let state: String
    public let turn: Turn?
    public let activity: Activity?
    public let worktree: Worktree?
    public let pending: [PendingConfirmInfo]?
    public let tree: Tree?
    public let diff: SessionDiffSummary?
    /// Facts git had not delivered (`worktree`, `diff`): their nil says nothing about the tree.
    public let notKnownYet: [String]?
    public let plan: SessionPlanProgress?
    /// ADR-0124 — nil from an older sidecar or a session that never read anything.
    public let graphUsage: SessionGraphUsage?
    /// ADR-0138 — nil from an older sidecar, or when the brief named no skills.
    public let skills: SessionSkills?
    public let lastTurn: LastTurn?
    /// ADR-0130 — nil from an older sidecar, or when the session waits on nothing.
    public let waitingOn: WaitingOn?
    /// ADR-0130 — nil from an older sidecar, or when nothing is waiting on the user.
    public let attention: Attention?
    public let cost: Cost?
    public let title: String?
    public let updatedAt: String?
    /// When the session was closed, by whichever client. nil for an open one, and from an older engine.
    public let closedAt: String?
    /// ADR-0108 — the posture this session's turns last ran with, so a tab
    /// restored from disk (or opened on another machine) comes back with the
    /// mode, models and gate it had rather than the app-wide defaults.
    public let posture: SessionPostureWire?
    /// ADR-0127 milestone 2 — set when the posture was changed through
    /// `PUT /api/sessions/posture`; the app echoes it on its next post and
    /// adopts the API-set posture (milestone 6). nil for a session that never
    /// used the route.
    public let postureRevision: Int?
    /// `user` | `supervisor` — who set it through the API.
    public let postureSource: String?
    /// ADR-0127 brief §10.4 — the tab's delegation and what the supervisor did to it.
    public let supervisor: SessionSupervisorWire?
    /// ADR-0022 — nil before the tab's first answer.
    public let context: SessionContextLoad?

    public static func decodeSnapshot(_ data: Data) -> [SessionWatchRowWire]? {
        struct Envelope: Decodable { let rows: ReadableList<SessionWatchRowWire> }
        return (try? JSONDecoder().decode(Envelope.self, from: data))?.rows.items
    }

    /// ADR-0130 addendum — when the sidecar process that answered started (ISO), so the app can say
    /// "since the restart at HH:MM". nil from an older sidecar.
    public static func decodeSidecarStartedAt(_ data: Data) -> String? {
        struct Envelope: Decodable { let sidecarStartedAt: String? }
        return (try? JSONDecoder().decode(Envelope.self, from: data))?.sidecarStartedAt
    }
}
