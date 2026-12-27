// LineComments — comments on lines of a diff, kept per tab and sent to that
// tab's chat as one message.
//
// A comment is anchored to line numbers on ONE side of the diff (old = the file
// before the agent's change, new = the file now) plus the text of those lines.
// When the diff changes, the comment is found again only if the same text is at
// the same numbers; otherwise it is flagged "line changed". It is never moved to
// another line by guessing.

import Foundation

public enum LineCommentSide: String, Codable, Sendable {
    case old, new

    fileprivate func number(_ line: UnifiedDiffLine) -> Int? {
        switch self {
        case .old: return line.oldNumber
        case .new: return line.newNumber
        }
    }
}

/// A line of a diff on screen: the hunk's position in the diff and the line's
/// position in that hunk.
public struct DiffLinePosition: Hashable, Sendable {
    public let hunk: Int
    public let line: Int

    public init(hunk: Int, line: Int) {
        self.hunk = hunk
        self.line = line
    }
}

public struct LineCommentAnchor: Codable, Equatable, Sendable {
    public let path: String
    public let side: LineCommentSide
    public let startLine: Int
    public let endLine: Int
    /// The text of `startLine...endLine` on that side.
    public let quote: [String]
    /// The lines around the range, when the hunk showed them. A lone `}` at the
    /// same number is not proof it is the same `}`.
    public let before: String?
    public let after: String?

    /// "12", or "5-7".
    public var lineRange: String {
        startLine == endLine ? "\(startLine)" : "\(startLine)-\(endLine)"
    }

    /// "line 12 (new side)"
    public var lineLabel: String {
        "\(startLine == endLine ? "line" : "lines") \(lineRange) (\(side.rawValue) side)"
    }

    /// The anchor for the lines between two positions, or nil when they share no
    /// side (a removed line and an added one) or are in different hunks. The new
    /// side wins when both ends exist on both, so an unchanged line is always
    /// filed under its current number.
    public static func make(
        path: String, hunks: [[UnifiedDiffLine]], from: DiffLinePosition, to: DiffLinePosition
    ) -> LineCommentAnchor? {
        guard from.hunk == to.hunk, hunks.indices.contains(from.hunk) else { return nil }
        let lines = hunks[from.hunk]
        guard lines.indices.contains(from.line), lines.indices.contains(to.line) else { return nil }
        for side in [LineCommentSide.new, .old] {
            guard let a = side.number(lines[from.line]), let b = side.number(lines[to.line]) else { continue }
            let start = min(a, b), end = max(a, b)
            func text(_ number: Int) -> String? { lines.first { side.number($0) == number }?.text }
            return LineCommentAnchor(
                path: path, side: side, startLine: start, endLine: end,
                quote: lines.filter { side.number($0).map { $0 >= start && $0 <= end } ?? false }.map(\.text),
                before: text(start - 1), after: text(end + 1))
        }
        return nil
    }

    /// Where the commented lines are in this diff of the file, or nil when they
    /// are no longer there as they were.
    public func positions(in hunks: [[UnifiedDiffLine]]) -> [DiffLinePosition]? {
        for (h, lines) in hunks.enumerated() {
            var found: [DiffLinePosition] = []
            var texts: [String] = []
            var same = true
            for (i, line) in lines.enumerated() {
                guard let n = side.number(line) else { continue }
                if n >= startLine && n <= endLine {
                    found.append(DiffLinePosition(hunk: h, line: i))
                    texts.append(line.text)
                } else if n == startLine - 1, let before, before != line.text {
                    same = false
                } else if n == endLine + 1, let after, after != line.text {
                    same = false
                }
            }
            if same, texts == quote { return found }
        }
        return nil
    }
}

public struct LineComment: Codable, Equatable, Identifiable, Sendable {
    public let id: UUID
    public let anchor: LineCommentAnchor
    public fileprivate(set) var text: String
    /// The diff no longer has the commented lines as they were.
    public fileprivate(set) var lineChanged = false
    /// Set once the comment went to the chat; it is never sent again.
    public fileprivate(set) var sentAt: Date? = nil
}

/// One tab's comments, oldest first.
public struct LineCommentList: Codable, Equatable, Sendable {
    /// Sent comments stay on their lines; only this many are kept.
    public static let sentKept = 100

    public private(set) var all: [LineComment] = []

    public init() {}

    public var pending: [LineComment] { all.filter { $0.sentAt == nil } }

    @discardableResult
    public mutating func add(_ anchor: LineCommentAnchor, text: String) -> LineComment? {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        let comment = LineComment(id: UUID(), anchor: anchor, text: trimmed)
        all.append(comment)
        return comment
    }

    public mutating func edit(_ id: UUID, text: String) {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, let i = all.firstIndex(where: { $0.id == id && $0.sentAt == nil }) else { return }
        all[i].text = trimmed
    }

    public mutating func delete(_ id: UUID) {
        all.removeAll { $0.id == id }
    }

    public mutating func markSent(_ ids: Set<UUID>, at date: Date) {
        for i in all.indices where ids.contains(all[i].id) && all[i].sentAt == nil {
            all[i].sentAt = date
        }
        var excess = all.count - pending.count - Self.sentKept
        guard excess > 0 else { return }
        all.removeAll { comment in
            guard excess > 0, comment.sentAt != nil else { return false }
            excess -= 1
            return true
        }
    }

    /// Check this file's comments against its current diff. `hunks` nil: the
    /// file has no pending change any more.
    public mutating func reconcile(path: String, hunks: [[UnifiedDiffLine]]?) {
        for i in all.indices where all[i].anchor.path == path {
            all[i].lineChanged = hunks.flatMap { all[i].anchor.positions(in: $0) } == nil
        }
    }
}

public enum LineCommentPersistence {
    public static func key(_ sessionId: String) -> String { "marvin.lineComments.\(sessionId)" }

    public static func load(sessionId: String, from defaults: UserDefaults) -> LineCommentList {
        guard let data = defaults.data(forKey: key(sessionId)),
              let list = try? JSONDecoder().decode(LineCommentList.self, from: data) else { return LineCommentList() }
        return list
    }

    public static func save(_ list: LineCommentList, sessionId: String, to defaults: UserDefaults) {
        guard !list.all.isEmpty, let data = try? JSONEncoder().encode(list) else {
            defaults.removeObject(forKey: key(sessionId))
            return
        }
        defaults.set(data, forKey: key(sessionId))
    }
}

/// The chat message a set of comments is sent as.
public enum LineCommentMessage {
    public static let maxLineLength = 200
    public static let maxQuoteLines = 8

    /// Same comments and cover, same text: ordered by file, then line.
    public static func format(_ comments: [LineComment], cover: String) -> String {
        let ordered = comments.sorted {
            let a = $0.anchor, b = $1.anchor
            if a.path != b.path { return a.path < b.path }
            if a.startLine != b.startLine { return a.startLine < b.startLine }
            if a.side != b.side { return a.side == .old }
            if a.endLine != b.endLine { return a.endLine < b.endLine }
            return $0.text < $1.text
        }
        var blocks: [String] = []
        let trimmed = cover.trimmingCharacters(in: .whitespacesAndNewlines)
        if !trimmed.isEmpty { blocks.append(trimmed) }
        blocks.append("\(ordered.count) line comment\(ordered.count == 1 ? "" : "s") on your changes "
            + "(\"new side\" is the file now, \"old side\" the file before your change):")
        for (i, comment) in ordered.enumerated() {
            var quote = comment.anchor.quote.prefix(maxQuoteLines).map(cut)
            let more = comment.anchor.quote.count - maxQuoteLines
            if more > 0 { quote.append("\u{2026} \(more) more line\(more == 1 ? "" : "s")") }
            let fence = String(repeating: "`", count: max(3, quote.map(longestBacktickRun).max().map { $0 + 1 } ?? 3))
            let changed = comment.lineChanged ? ", line changed since this comment" : ""
            blocks.append(([
                "\(i + 1). \(comment.anchor.path), \(comment.anchor.lineLabel)\(changed)",
                fence,
            ] + quote + [fence, closingFences(comment.text)]).joined(separator: "\n"))
        }
        return blocks.joined(separator: "\n\n")
    }

    private static func cut(_ line: String) -> String {
        let line = line.replacingOccurrences(of: "\r", with: "")
        return line.count > maxLineLength ? String(line.prefix(maxLineLength)) + "\u{2026}" : line
    }

    private static func longestBacktickRun(_ line: String) -> Int {
        var longest = 0, run = 0
        for c in line {
            run = c == "`" ? run + 1 : 0
            longest = max(longest, run)
        }
        return longest
    }

    /// A code fence the comment opened and never closed would swallow the next one.
    private static func closingFences(_ text: String) -> String {
        let fences = text.components(separatedBy: "\n")
            .filter { $0.trimmingCharacters(in: .whitespaces).hasPrefix("```") }.count
        return fences % 2 == 0 ? text : text + "\n```"
    }
}
