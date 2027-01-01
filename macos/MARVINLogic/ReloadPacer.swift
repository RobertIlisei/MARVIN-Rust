import Foundation

/// When a view that mirrors a noisy source reloads itself.
///
/// The Files pane refetched the whole project tree 250 ms after every batch of
/// file events. With seven agent tabs writing, that was a request every few
/// seconds, each a walk of 99,000 entries, several at once (2026-12-24). Now:
/// after `quiet` seconds without an event, never twice within `gap` seconds, and
/// at the latest `gap` seconds after the first event nobody has seen yet.
public struct ReloadPacer {
    public static let quiet: TimeInterval = 2
    public static let gap: TimeInterval = 15

    private let quiet: TimeInterval
    private let gap: TimeInterval
    private var firstUnseen: Date?
    private var lastEvent: Date?
    private var lastReload: Date?

    public init(quiet: TimeInterval = Self.quiet, gap: TimeInterval = Self.gap) {
        self.quiet = quiet
        self.gap = gap
    }

    public mutating func event(at now: Date) {
        firstUnseen = firstUnseen ?? now
        lastEvent = now
    }

    /// When to reload; nil when nothing changed since the last one.
    public var due: Date? {
        guard let firstUnseen, let lastEvent else { return nil }
        let settled = min(lastEvent.addingTimeInterval(quiet), firstUnseen.addingTimeInterval(gap))
        return max(settled, lastReload?.addingTimeInterval(gap) ?? settled)
    }

    /// Call when a reload STARTS: an event during it is news again.
    public mutating func reloaded(at now: Date) {
        firstUnseen = nil
        lastEvent = nil
        lastReload = now
    }
}
