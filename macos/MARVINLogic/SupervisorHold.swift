// SupervisorHold — whether what a tab waits with is the supervisor's to answer
// (ADR-0151). The user talks to the supervisor, and the supervisor to the tabs:
// under a mandate that covers it, such a tab is not counted, marked or announced
// as one that needs the user. It is again once the supervisor leaves it to them,
// no longer answers for the tab (off, paused, stopped), or has had it for
// `time`: no tab waits unseen.

import Foundation

public enum SupervisorHold {
    public static let time: TimeInterval = 300

    /// `left`: a card of this tab is in the user's inbox. A wait with no start time is the user's.
    public static func holds(_ e: SessionEntry, status: SupervisorStatus?, left: Bool, now: Date) -> Bool {
        guard !left, status?.answers(e) == true else { return false }
        let starts = e.pendingConfirms.values.map(\.since) + (e.attention.map { [$0.since] } ?? [])
        let dates = starts.map { $0.flatMap(SessionLedger.parseISO) }
        guard !dates.contains(nil), let first = dates.compactMap({ $0 }).min() else { return false }
        return now.timeIntervalSince(first) < time
    }
}
