import Foundation

/// When to start the sidecar again after it died on its own, and when to stop
/// trying (ADR-0142). Pure: the randomness is injected.
public struct RespawnPolicy {
    /// Seconds before attempt 1…8, before jitter.
    public static let standardDelays: [TimeInterval] = [1, 1, 2, 4, 8, 16, 30, 30]
    /// A process that lived this long was healthy: the next death starts over.
    public static let stableAfter: TimeInterval = 60
    /// Each delay is spread by ± this share of itself.
    public static let jitter = 0.2

    private let delays: [TimeInterval]
    private let random: () -> Double
    /// Attempts used since the last reset.
    public private(set) var attempts = 0

    /// `random` returns a value in `0..<1`.
    public init(delays: [TimeInterval] = RespawnPolicy.standardDelays,
                random: @escaping () -> Double = { Double.random(in: 0..<1) }) {
        self.delays = delays
        self.random = random
    }

    /// The wait before the next attempt after a process that ran `uptime`
    /// seconds died, or nil when the budget is spent.
    public mutating func nextDelay(uptime: TimeInterval) -> TimeInterval? {
        if uptime >= Self.stableAfter { reset() }
        guard attempts < delays.count else { return nil }
        let base = delays[attempts]
        attempts += 1
        return base * (1 + Self.jitter * (2 * random() - 1))
    }

    public mutating func reset() { attempts = 0 }
}
