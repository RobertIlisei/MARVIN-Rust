// FriendlyDate — the tab tooltip printed "last active 2026-11-24T16:30:45.057Z"
// (UX review R2-19). `ISO8601DateFormatter()` with default options refuses
// fractional seconds, and the sidecar always writes them, so the parse failed
// and the helper fell back to the raw string. This parses both shapes.

import Foundation

public enum FriendlyDate {
    // Kept: a list asks for the date of every row it draws, and making a formatter
    // costs far more than using one. Both are safe to use from any thread.
    nonisolated(unsafe) private static let withFraction: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()
    nonisolated(unsafe) private static let plain = ISO8601DateFormatter()

    public static func parse(_ iso: String) -> Date? {
        withFraction.date(from: iso) ?? plain.date(from: iso)
    }

    /// "HH:mm" for a time on the same day as `now`, "M/d" before; the raw text
    /// only when it cannot be read as a date.
    public static func short(_ iso: String, now: Date = Date(), calendar: Calendar = .current) -> String {
        guard let date = parse(iso) else { return iso }
        let f = DateFormatter()
        f.calendar = calendar
        f.timeZone = calendar.timeZone
        f.dateFormat = calendar.isDate(date, inSameDayAs: now) ? "HH:mm" : "M/d"
        return f.string(from: date)
    }

    /// "2 Oct 2026", for a date in a sentence; the raw text when it is not a date.
    public static func day(_ iso: String, calendar: Calendar = .current) -> String {
        guard let date = parse(iso) else { return iso }
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.calendar = calendar
        f.timeZone = calendar.timeZone
        f.dateFormat = "d MMM yyyy"
        return f.string(from: date)
    }

    /// "16:30 (3 h 59 min ago)" — a time and an age, for a tooltip.
    public static func lastActive(_ iso: String, now: Date = Date(), calendar: Calendar = .current) -> String {
        guard let date = parse(iso) else { return iso }
        return "\(short(iso, now: now, calendar: calendar)) (\(SessionWait.duration(since: date, now: now)) ago)"
    }
}
