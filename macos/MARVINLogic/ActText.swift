// ActText — a text of an act as it stands beside a button that says yes to it.
//
// What the user reads must be what runs. A character that has no picture, or
// that changes the order of the others, stands there as a mark; empty lines
// that would push the rest out of sight are one line with their number; and
// what is cut is counted, so that the button can wait until it was opened.
// The text itself never changes: a copy, an edit and the act use the original.

import Foundation

public struct ActText: Equatable, Sendable {
    public struct Run: Equatable, Sendable {
        /// `mark` is a character that cannot be seen; `fold` counts what was folded.
        public enum Kind: Equatable, Sendable { case plain, mark, fold }
        public let text: String
        public let kind: Kind
        public init(_ text: String, _ kind: Kind = .plain) { self.text = text; self.kind = kind }
    }

    public struct Line: Equatable, Sendable {
        public var runs: [Run]
        /// The lines of the text it stands for; more than one when they were empty.
        public var stands: Int
        public var text: String { runs.map(\.text).joined() }
    }

    /// What is seen without a click: this many lines, and 50 characters for each.
    public static let mostLines = 8

    /// All of it.
    public let lines: [Line]
    /// Its start; the same as `lines` when nothing is cut.
    public let head: [Line]
    /// "40 more lines"; nil when nothing is cut.
    public let missing: String?
    /// How many characters stand there as marks.
    public let hidden: Int
    public let rightToLeft: Bool
    private let mixed: [String]
    private let mixedAddresses: [String]

    public init(_ raw: String, most: Int = ActText.mostLines) {
        let read = Self.read(raw)
        lines = read.lines; hidden = read.hidden; rightToLeft = read.rightToLeft
        (head, missing) = Self.start(read.lines, most: most)
        (mixed, mixedAddresses) = LookalikeLetters.words(in: raw)
    }

    public var isCut: Bool { missing != nil }

    /// What the reader must know about the marks. A sentence is drawn as its letters go, code letter after letter.
    public func note(isCode: Bool) -> String? {
        var out: [String] = []
        if hidden > 0 {
            out.append(hidden == 1 ? "1 character in it cannot be seen. It stands here as \\u{…}."
                                   : "\(hidden) characters in it cannot be seen. They stand here as \\u{…}.")
        }
        return rest(isCode: isCode, of: out)
    }

    /// The same for a text the user is changing: a field cannot show a mark.
    public var fieldNote: String? {
        let marks = lines.flatMap(\.runs).filter { $0.kind == .mark }.map(\.text)
        guard !marks.isEmpty else { return rest(isCode: false, of: []) }
        let kinds = marks.reduce(into: [String]()) { if !$0.contains($1), $0.count < 4 { $0.append($1) } }
        let them = kinds.joined(separator: ", ")
        return rest(isCode: false, of: [marks.count == 1 ? "1 character in this text cannot be seen: \(them)." : "\(marks.count) characters in this text cannot be seen, such as \(them)."])
    }

    private func rest(isCode: Bool, of before: [String]) -> String? {
        var out = before
        if rightToLeft {
            out.append(isCode ? "Some of it is written from right to left; here it stands in the order it is read by a program."
                              : "Some of it is written from right to left, so its words can stand in another order than they are read.")
        }
        let words = isCode ? mixed : mixedAddresses
        if !words.isEmpty {
            out.append("“\(words.prefix(3).joined(separator: "”, “"))” \(words.count == 1 ? "has" : "have") letters of another alphabet that look like Latin ones.")
        }
        return out.isEmpty ? nil : out.joined(separator: " ")
    }

    /// For a name or a sentence on a card: the marks and folds in it, nothing cut.
    public static func visible(_ raw: String) -> String {
        if raw.utf8.allSatisfy({ $0 >= 0x20 && $0 < 0x7F }), !raw.contains(longGap) { return raw }
        return read(raw).lines.map(\.text).joined(separator: "\n")
    }

    // MARK: Reading

    private static let longGap = String(repeating: " ", count: 40)

    private static func read(_ raw: String) -> (lines: [Line], hidden: Int, rightToLeft: Bool) {
        var lines: [Line] = [], hidden = 0, rightToLeft = false, empty = 0
        func endEmpty() {
            if empty > 3 { lines.append(Line(runs: [Run("\(empty) empty lines", .fold)], stands: empty)) }
            else { for _ in 0..<empty { lines.append(Line(runs: [], stands: 1)) } }
            empty = 0
        }
        var parts = raw.unicodeScalars.split(separator: "\n", omittingEmptySubsequences: false)
        // The line break that ends a file is no line of its own.
        if parts.count > 1, parts.last?.isEmpty == true { parts.removeLast() }
        for part in parts {
            if part.allSatisfy({ $0 == " " || $0 == "\t" }) { empty += 1; continue }
            endEmpty()
            let line = runs(Array(part))
            hidden += line.hidden
            rightToLeft = rightToLeft || part.contains(where: isRightToLeft)
            lines.append(Line(runs: line.runs, stands: 1))
        }
        endEmpty()
        return (lines, hidden, rightToLeft)
    }

    private static func runs(_ s: [Unicode.Scalar]) -> (runs: [Run], hidden: Int) {
        var out: [Run] = [], plain = String.UnicodeScalarView(), hidden = 0, i = 0
        func flush() {
            if !plain.isEmpty { out.append(Run(String(plain))); plain = .init() }
        }
        while i < s.count {
            if s[i] == " " || s[i] == "\t" {
                var end = i
                while end < s.count, s[end] == " " || s[end] == "\t" { end += 1 }
                if end - i >= longGap.count { flush(); out.append(Run(" \(end - i) spaces ", .fold)) }
                else { plain.append(contentsOf: s[i..<end]) }
                i = end
                continue
            }
            if isHidden(s, i) {
                flush()
                out.append(Run("\\u{" + String(s[i].value, radix: 16, uppercase: true) + "}", .mark))
                hidden += 1
            } else {
                plain.append(s[i])
            }
            i += 1
        }
        flush()
        return (out, hidden)
    }

    /// It has no picture of its own, or it moves the others: a control or format character, a space that is not the
    /// space a program splits at, a letter without a shape.
    private static func isHidden(_ s: [Unicode.Scalar], _ i: Int) -> Bool {
        let c = s[i]
        if c.isASCII { return c.value < 0x20 || c.value == 0x7F }
        // Inside an emoji these two only join its parts.
        if c.value == 0xFE0F || c.value == 0x200D, i > 0, isPicture(s[i - 1]) {
            if c.value == 0xFE0F || (i + 1 < s.count && isPicture(s[i + 1])) { return false }
        }
        switch c.properties.generalCategory {
        case .control, .format, .lineSeparator, .paragraphSeparator, .spaceSeparator, .privateUse, .surrogate, .unassigned: return true
        default: return c.properties.isDefaultIgnorableCodePoint || c.value == 0x2800
        }
    }

    private static func isPicture(_ c: Unicode.Scalar) -> Bool { c.value == 0xFE0F || (c.value > 0xFF && c.properties.isEmoji) }

    private static func isRightToLeft(_ c: Unicode.Scalar) -> Bool {
        switch c.value {
        case 0x590...0x8FF, 0xFB1D...0xFDFF, 0xFE70...0xFEFE, 0x10800...0x10FFF, 0x1E800...0x1EFFF: return true
        default: return false
        }
    }

    // MARK: Cutting

    private static func start(_ lines: [Line], most: Int) -> ([Line], String?) {
        var head: [Line] = [], left = most * 50, cut = 0
        for line in lines {
            let length = line.text.count
            guard head.count < most, length <= left || head.isEmpty else { break }
            if length > left {
                head.append(Line(runs: first(left, of: line.runs), stands: line.stands))
                cut = length - left
                break
            }
            head.append(line)
            left -= length
        }
        let rest = lines.dropFirst(head.count).reduce(0) { $0 + $1.stands }
        let more = [cut > 0 ? "\(cut) more character\(cut == 1 ? "" : "s")" : nil,
                    rest > 0 ? "\(rest) more line\(rest == 1 ? "" : "s")" : nil].compactMap { $0 }
        return (head, more.isEmpty ? nil : more.joined(separator: " and "))
    }

    private static func first(_ n: Int, of runs: [Run]) -> [Run] {
        var out: [Run] = [], left = n
        for r in runs where left > 0 {
            out.append(Run(String(r.text.prefix(left)), r.kind))
            left -= min(left, r.text.count)
        }
        return out
    }
}

/// The parts of an act as a card shows them before and after its “Show All”.
public struct ActParts: Equatable, Sendable {
    public struct Part: Equatable, Sendable {
        public let part: SupervisorActPart
        public let text: ActText
    }

    /// Parts seen without a click.
    public static let mostParts = 8

    public let all: [Part]

    public init(_ parts: [SupervisorActPart], most: Int = ActText.mostLines) {
        all = parts.map { Part(part: $0, text: ActText($0.text, most: most)) }
    }

    public var head: [Part] { Array(all.prefix(Self.mostParts)) }
    /// "2 more parts"; nil when all of them are there.
    public var missing: String? {
        let n = all.count - head.count
        return n > 0 ? "\(n) more part\(n == 1 ? "" : "s")" : nil
    }
    /// The lines of all of it.
    public var lines: Int { all.reduce(0) { $0 + $1.text.lines.count } }
    /// The button that says yes waits until this was opened.
    public var isCut: Bool { missing != nil || all.contains { $0.text.isCut } }
}
