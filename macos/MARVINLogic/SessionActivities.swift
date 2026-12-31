// SessionActivities — what each running turn does at this moment (thinking,
// writing, using a tool), apart from the ledger.
//
// It changes with every tool of every tab, and only a row's second line and the
// orb say it. In the ledger each change drew the whole window again: the chat,
// its header, the tab strip and every row, for a tab that is not on screen
// (ADR-0062).

import Foundation

public struct SessionActivities: Equatable, Sendable {
    private struct Now: Equatable {
        let turnId: String
        let state: SessionActivityState
        let tool: String?
    }
    private var now: [String: Now] = [:]

    public init() {}

    /// Takes an activity of a turn that the ledger knows. False for all else,
    /// which is the ledger's: an activity can be the first word of a new turn.
    public mutating func take(_ event: SessionFeedEvent, ledger: SessionLedger) -> Bool {
        guard case .activity(let id, let turnId, let state, let tool) = event, ledger[id]?.liveTurnId == turnId else { return false }
        now[id] = Now(turnId: turnId, state: state, tool: state == .tool ? tool : nil)
        return true
    }

    /// The entry with what its turn does now. What was heard of an earlier turn says nothing.
    public func applied(to entry: SessionEntry) -> SessionEntry {
        guard let heard = now[entry.id], heard.turnId == entry.liveTurnId else { return entry }
        var e = entry
        e.activity = heard.state
        e.activityTool = heard.tool
        return e
    }

    public mutating func forget(_ id: String) { now[id] = nil }
}
