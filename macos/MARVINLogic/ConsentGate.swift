// ConsentGate — a yes needs a look first.
//
// A button that says yes often comes up where another one was: "Read All of It
// First…" turns into "Allow", and after an answer the next request takes the
// same place. The second half of a double click, or a held ⌘⏎, was meant for
// the button before. So a consent button takes nothing for a moment after it
// appears, or after what it stands for changes.

import Foundation

public struct ConsentGate: Equatable, Sendable {
    public static let wait: TimeInterval = 0.6

    private var since: TimeInterval?

    public init() {}

    /// `now` only goes forward, as `ProcessInfo.systemUptime` does.
    public mutating func appeared(at now: TimeInterval) { since = now }

    /// `repeated`: the key was held down, which is no new decision.
    public func takes(at now: TimeInterval, repeated: Bool = false) -> Bool {
        guard let since, !repeated else { return false }
        return now - since >= Self.wait
    }
}
