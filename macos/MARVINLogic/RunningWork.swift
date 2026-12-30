// RunningWork — what a quit would stop, in every project.
//
// `MarvinBridge.isBusy` speaks of the tab on screen only, so a turn a script
// had started in another tab was ended without a question. Pure, so what counts
// and what is said are test-pinned.

import Foundation

public struct RunningWork: Equatable, Sendable {
    public struct Tab: Equatable, Sendable {
        public let id: String
        public let name: String
        /// A running turn; else a background job of its own.
        public let isTurn: Bool
    }

    public private(set) var tabs: [Tab] = []

    public init() {}

    /// Counts a tab once. One that only waits for a time or for its person is
    /// not stopped by a quit: it goes on after the next start.
    public mutating func add(id: String, name: String, turn: Bool, waitsOn: String?) {
        guard turn || waitsOn == "job", !tabs.contains(where: { $0.id == id }) else { return }
        tabs.append(Tab(id: id, name: name, isTurn: turn))
    }

    public mutating func add(_ rows: [SessionWatchRowWire]) {
        for row in rows {
            add(id: row.marvinSessionId, name: SessionDisplayName.make(id: row.marvinSessionId, isDraft: false, firstMessage: nil,
                                                                        title: row.title, branch: row.worktree?.branch ?? row.tree?.branch),
                turn: row.turn != nil, waitsOn: row.waitingOn?.kind)
        }
    }

    /// "2 tabs are working." Nil when nothing runs.
    var headline: String? {
        let turns = tabs.filter(\.isTurn).count, jobs = tabs.count - turns
        let working = turns == 1 ? "1 tab is working" : "\(turns) tabs are working"
        if jobs == 0 { return turns == 0 ? nil : working + "." }
        let waiting = jobs == 1 ? "has a background job running" : "have background jobs running"
        if turns == 0 { return "\(jobs) tab\(jobs == 1 ? "" : "s") \(waiting)." }
        return "\(working) and \(jobs) \(waiting)."
    }

    var stops: String { "Quitting stops \(tabs.count == 1 ? "it" : "them")." }
}
