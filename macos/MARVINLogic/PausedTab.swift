// PausedTab: a tab that stopped by itself and waits for the person's Continue
// (ADR-0130). It ran as many automatic turns in a row as the engine allows, or a
// follow-up it had planned was given up. What the row in Sessions, the card over
// the message box and the notification say about it is decided here, once.

import Foundation

public struct PausedTab: Equatable, Sendable {
    /// `MAX_CHAIN_DEPTH` of the engine; a test holds the two together.
    public static let limit = 8

    public let item: SessionWatchRowWire.Attention
    public let openSteps: Int

    /// nil when the tab runs, is closed, or waits for something else.
    public init?(_ e: SessionEntry?) {
        guard let e, let item = e.attention, item.kind == "chain-cap", !e.isLive, !e.isClosed else { return nil }
        self.item = item
        openSteps = e.plan.map { max(0, $0.open ?? ($0.total - $0.done)) } ?? 0
    }

    /// "Paused after 8 automatic turns. 3 plan steps open."
    public var headline: String {
        let why = item.reason == "dropped" ? "Paused: a planned follow-up did not run." : "Paused after \(Self.limit) automatic turns."
        guard openSteps > 0 else { return why }
        return "\(why) \(openSteps) plan step\(openSteps == 1 ? "" : "s") open."
    }

    /// What did not start. nil when the headline has said it.
    public var detail: String? {
        let text = item.excerpt.trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty || (item.reason == "limit" && openSteps > 0) ? nil : text
    }
}

/// The presses of Continue on their way to the engine, and what became of them.
/// The engine starts one turn however often it is asked; this keeps the button
/// quiet meanwhile and puts a failure into the row it belongs to.
public struct ContinueRequests: Equatable, Sendable {
    private struct Failure: Equatable, Sendable {
        let since: String?
        let text: String
    }

    private var busy: Set<String> = []
    private var failures: [String: Failure] = [:]

    public init() {}

    /// false: one is on its way already.
    public mutating func begin(_ id: String) -> Bool {
        guard busy.insert(id).inserted else { return false }
        failures[id] = nil
        return true
    }

    public mutating func end(_ id: String, since: String?, failure: String?) {
        busy.remove(id)
        failures[id] = failure.map { Failure(since: since, text: $0) }
    }

    public func isBusy(_ id: String) -> Bool { busy.contains(id) }

    public func failure(_ id: String, _ item: SessionWatchRowWire.Attention) -> String? {
        guard let failure = failures[id], failure.since == item.since else { return nil }
        return failure.text
    }
}
