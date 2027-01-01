// EditorLines — where the lines of an open file start.
//
// The gutter's numbers, the change marks, the status bar and "go to line" all
// ask which line a place in the text belongs to. Counted from the top each
// time, that costs the whole file for every key and every scrolled frame. Here
// it is counted once and then follows each edit.
//
// A line ends at "\n", "\r\n" or a lone "\r", so a CRLF file has one line for
// each pair. A text that ends in a line break has a last, empty line, as an
// empty text has one. Offsets are UTF-16, the unit of `NSString` and AppKit.

import Foundation

public struct EditorLines: Equatable, Sendable {
    /// The offset of each line's first character; the first is 0.
    public private(set) var starts: [Int] = [0]

    public init() {}

    public init(_ text: NSString) {
        starts += Self.starts(in: text, from: 1, through: text.length)
    }

    public var count: Int { starts.count }

    /// The line an offset is on, from 1.
    public func line(at offset: Int) -> Int {
        var low = 0, high = starts.count
        while high - low > 1 {
            let middle = (low + high) / 2
            if starts[middle] <= offset { low = middle } else { high = middle }
        }
        return low + 1
    }

    /// Where a line starts. A line past the end is the last one.
    public func start(of line: Int) -> Int { starts[min(max(line, 1), count) - 1] }

    /// `edited` is the changed part of `text` as it is now, `delta` how much
    /// longer the text became: what `NSTextStorage` says after an edit.
    public mutating func follow(_ text: NSString, edited: NSRange, delta: Int) {
        let end = edited.location + edited.length
        // Whether a line starts at a place depends on the character before it and,
        // for "\r\n", on the one there: an edit decides about its own first place,
        // and about the one right after it.
        let first = starts.firstIndex(after: edited.location - 1)
        let last = starts.firstIndex(after: end - delta)
        let between = Self.starts(in: text, from: max(edited.location, 1), through: end)
        let kept = max(first, 1)
        if delta != 0 { for i in last..<starts.count { starts[i] += delta } }
        starts.replaceSubrange(kept..<max(kept, last), with: between)
    }

    private static func starts(in text: NSString, from first: Int, through last: Int) -> [Int] {
        guard first <= last else { return [] }
        // The character before the first place up to the one at the last.
        let range = NSRange(location: first - 1, length: min(last + 1, text.length) - first + 1)
        var characters = [unichar](repeating: 0, count: range.length)
        text.getCharacters(&characters, range: range)
        var found: [Int] = []
        for i in 0...(last - first) {
            let before = characters[i]
            guard before == 10 || before == 13 else { continue }
            if before == 13, i + 1 < characters.count, characters[i + 1] == 10 { continue }
            found.append(first + i)
        }
        return found
    }
}

private extension Array where Element == Int {
    /// In a rising array, the index of the first element larger than `value`.
    func firstIndex(after value: Int) -> Int {
        var low = 0, high = count
        while low < high {
            let middle = (low + high) / 2
            if self[middle] > value { high = middle } else { low = middle + 1 }
        }
        return low
    }
}
