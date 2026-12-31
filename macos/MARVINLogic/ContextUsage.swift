// ContextUsage — pure helpers for the AppStatusBar context-pressure
// segment (ADR-0022 §2). Two responsibilities:
//
//   1. Parse the `usage` block from a Claude CLI `cli.event` payload
//      and compute the resident-context-token count = bytes the model
//      walks every turn = `cache_read_input_tokens + input_tokens`.
//      `cache_creation_input_tokens` is *not* added — those are
//      tokens being WRITTEN to cache for the next turn, not bytes the
//      model walked this turn, so summing them double-counts on
//      re-cache turns.
//
//   2. Classify a token count into one of four bands for the colour
//      ramp. Bands are tuned for Sonnet 4.x's 200K window and the
//      user's reported pain point at ~145K (ADR-0022 §2):
//
//        < 40K  → healthy   (tertiary text)
//        < 80K  → climbing  (secondary text)
//        < 140K → high      (orange)
//        ≥ 140K → critical  (red)
//
// Both helpers are pure functions so they pin cleanly in unit tests
// without standing up a full chat session.

import Foundation

/// Resident-context band for the colour ramp. Stable enum values so
/// the AppStatusBar can switch on the case without re-reading the
/// thresholds.
public enum ContextBand: String, Sendable {
    case healthy
    case climbing
    case high
    case critical

    /// High and critical pressure break out of the bar's grey into orange and
    /// red; the glyph says the same thing without colour, for the user who
    /// cannot tell them apart (audit W8).
    public var needsWarningGlyph: Bool { self == .high || self == .critical }

    /// Hint copy shown on hover. Kept here so the band → text
    /// mapping is single-source-of-truth.
    public var hint: String {
        switch self {
        case .healthy: return "Context healthy"
        case .climbing: return "Climbing — long sessions slow"
        case .high: return "High — decisions getting slow"
        case .critical: return "Approaching limit — start a new session"
        }
    }
}

/// How full a tab's context is, as the engine says (ADR-0022).
public struct SessionContextLoad: Decodable, Equatable, Sendable {
    public let tokens: Int
    public let window: Int
    public let band: ContextBand
    /// The program summarises the conversation now; only while a turn runs.
    public internal(set) var compacting: Bool

    public init(from decoder: Decoder) throws {
        enum Key: CodingKey { case tokens, window, band, compacting }
        let c = try decoder.container(keyedBy: Key.self)
        tokens = try c.decode(Int.self, forKey: .tokens)
        window = try c.decode(Int.self, forKey: .window)
        band = (try? c.decode(String.self, forKey: .band)).flatMap(ContextBand.init) ?? ContextUsageReader.band(forTokens: tokens, window: window)
        compacting = (try? c.decode(Bool.self, forKey: .compacting)) ?? false
    }

    /// The engine tells of a change of band, not of each answer: the tab on screen has the newer count.
    public func with(tokens: Int?) -> Self {
        guard let tokens else { return self }
        return Self(tokens: tokens, window: window, band: ContextUsageReader.band(forTokens: tokens, window: window), compacting: compacting)
    }

    private init(tokens: Int, window: Int, band: ContextBand, compacting: Bool) {
        self.tokens = tokens; self.window = window; self.band = band; self.compacting = compacting
    }

    /// For a tab that is not on screen: nothing until it matters, then the
    /// words of the status bar.
    public var text: String? {
        guard band.needsWarningGlyph else { return nil }
        return compacting ? Compaction.activity : "ctx \(figure)"
    }

    public var spoken: String { (compacting ? "\(Compaction.headline)." : "Context \(figure).") + " \(band.hint)" }

    private var figure: String { StatusBarText.contextFigure(residentTokens: tokens, window: window) }
}

public enum ContextUsageReader {
    /// Classify a resident-context-token count into one of four bands.
    /// Boundaries are inclusive on the upper side: 39_999 is healthy,
    /// 40_000 is climbing, etc. Pinned by `context-band` test.
    public static func band(forTokens tokens: Int) -> ContextBand {
        if tokens < 40_000 { return .healthy }
        if tokens < 80_000 { return .climbing }
        if tokens < 140_000 { return .high }
        return .critical
    }

    /// Window-relative band: classify resident tokens as a FRACTION of the
    /// model's actual context window. The fractions match the legacy 200K
    /// thresholds (40K/80K/140K → 20%/40%/70%) so existing sessions are
    /// unchanged, but a 1M `[1m]` model now bands at 200K/400K/700K instead
    /// of being flagged "critical" at 140K (14% of its real capacity).
    /// Pinned by `context-band-window` test.
    public static func band(forTokens tokens: Int, window: Int) -> ContextBand {
        let w = window > 0 ? window : 200_000
        let frac = Double(tokens) / Double(w)
        if frac < 0.20 { return .healthy }
        if frac < 0.40 { return .climbing }
        if frac < 0.70 { return .high }
        return .critical
    }

    /// The window of a model by its id alone (`ModelFacts`): the `[1m]` marker,
    /// else the family and its version. Lets the status-bar chip colour itself
    /// without waiting on the /api/context fetch. Pinned by `context-window` test.
    public static func contextWindow(forModelId id: String?) -> Int {
        id.map(ModelFacts.contextWindow) ?? 200_000
    }

    /// The window to divide by, in order of authority.
    ///
    /// `engine` is where the tab's conversation is summarised, as the engine
    /// tells every view. `reported` is what this tab's own events said last
    /// (`window(after:cliEventData:)`, ADR-0087). `server` is `/api/context`'s figure. The model-id guess is
    /// the last resort, and it is a GUESS: a model of no family it knows is
    /// taken for 200K. A guess that is too low tells the user to throw away a
    /// session that is fine, so there is one resolver for every surface that
    /// shows a window.
    public static func resolveWindow(engine: Int? = nil, reported: Int?, server: Int?, modelId: String?) -> Int {
        if let engine, engine > 0 { return engine }
        if let reported, reported > 0 { return reported }
        if let server, server > 0 { return server }
        return contextWindow(forModelId: modelId)
    }

    /// What there is to fill, once this event is counted in: where the
    /// conversation is summarised, as a turn's first event says, and never more
    /// than the model's own window from its last one.
    public static func window(after known: Int?, cliEventData data: Data) -> Int? {
        struct Baseline: Decodable { let type: String; let subtype: String?; let autoCompactThreshold: Int? }
        if let m = try? JSONDecoder().decode(Baseline.self, from: data), m.type == "system", m.subtype == "marvin.context.baseline" {
            return m.autoCompactThreshold.flatMap { $0 > 0 ? $0 : nil }
        }
        guard let model = reportedContextWindow(cliEventData: data) else { return known }
        return min(known ?? model, model)
    }

    /// The context window the SDK ITSELF reported for this turn.
    ///
    /// Every `result` event carries `modelUsage[<model>].contextWindow` — the
    /// authoritative number, straight from the model that just ran. MARVIN
    /// inferred the window from the model id instead: correct for today's
    /// models (verified 2026-08-30: the SDK reports exactly 200000 for
    /// Sonnet 5, Fable 5 and Haiku 4.5), but right by coincidence. It would
    /// be wrong the moment a model ships a different window, or when a 1M
    /// session is keyed by an id without the `[1m]` marker.
    ///
    /// Returns the largest window across the models used this turn — a turn
    /// can involve the executor plus an advisor on a different model, and the
    /// bar is about the main conversation's headroom. Nil when the event has
    /// no usable figure, so callers keep their id-based estimate.
    public static func reportedContextWindow(cliEventData data: Data) -> Int? {
        guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              json["type"] as? String == "result",
              let usage = json["modelUsage"] as? [String: Any]
        else { return nil }
        var best: Int?
        for (_, value) in usage {
            guard let entry = value as? [String: Any],
                  let window = entry["contextWindow"] as? Int,
                  window > 0
            else { continue }
            best = max(best ?? 0, window)
        }
        return best
    }

    /// Read the `usage` block from a cli.event payload and return
    /// `(resident, billable)` token counts. `resident` drives the
    /// status-bar colour ramp; `billable` is shown in the hover
    /// tooltip as the "new this turn" figure (cache_creation +
    /// input — the bytes that will actually bill).
    ///
    /// Returns `(nil, nil)` when the payload is not an assistant
    /// event with `usage`. Pinned by `context-tokens` test.
    public static func read(
        cliEventData data: Data
    ) -> (resident: Int?, billable: Int?) {
        guard let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = json["type"] as? String,
              type == "assistant",
              // A subagent has a context of its own.
              !(json["parent_tool_use_id"] is String),
              let message = json["message"] as? [String: Any],
              let usage = message["usage"] as? [String: Any]
        else { return (nil, nil) }
        let cacheRead = usage["cache_read_input_tokens"] as? Int ?? 0
        let input = usage["input_tokens"] as? Int ?? 0
        let cacheCreation = usage["cache_creation_input_tokens"] as? Int ?? 0
        let resident = cacheRead + input
        let billable = cacheCreation + input
        // Treat all-zero as no signal yet (initial event before the
        // server reports usage).
        if resident == 0 && billable == 0 { return (nil, nil) }
        return (resident, billable)
    }
}

/// ADR-0118 — the one visible trace of a turn's fixed context load. The
/// sidecar emits a `marvin.context.baseline` system event per turn; above half
/// the window this returns a quiet chat row naming what fills it. Below that it
/// returns nil: the status bar already shows the running total, and a row on
/// every turn would be noise.
public enum ContextBaselineNotice {
    private struct Payload: Decodable {
        let type: String?
        let subtype: String?
        let totalTokens: Int?
        let maxTokens: Int?
        let share: Double?
        let used: [Part]?
        struct Part: Decodable {
            let name: String
            let tokens: Int
        }
    }

    public static let threshold = 0.5

    public static func text(cliEventData data: Data) -> String? {
        guard let p = try? JSONDecoder().decode(Payload.self, from: data),
              p.type == "system", p.subtype == "marvin.context.baseline",
              let share = p.share, share > threshold,
              let total = p.totalTokens, let max = p.maxTokens, max > 0
        else { return nil }
        let k = { (n: Int) in "\(Int((Double(n) / 1000).rounded()))K" }
        let parts = (p.used ?? []).sorted { $0.tokens > $1.tokens }.prefix(2)
            .map { "\($0.name) \(k($0.tokens))" }
        var s = "context: \(k(total)) of \(k(max)) (\(Int((share * 100).rounded())) %) in use before any work"
        if !parts.isEmpty { s += " · largest: " + parts.joined(separator: ", ") }
        return s
    }
}
