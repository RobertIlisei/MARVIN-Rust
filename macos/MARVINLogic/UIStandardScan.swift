// UIStandardScan — the source checks behind the UI standard (ADR-0149).
//
// The standard is only held if the next screen cannot quietly leave it, so the
// test runner reads `macos/MARVIN/*.swift` and reports:
//
//   - text set below 11 pt (a literal size, or one of SwiftUI's 10 pt styles);
//   - `.secondary` / `.tertiary` / system state colours used as a foreground,
//     none of which reaches 4.5:1 in light appearance.
//
// A glyph is not text: a small font on an `Image` is allowed. A file that must
// keep a system style (a native `List` row, whose selection recolours
// hierarchical styles) marks the line with `// ui-standard:allow <reason>`.

import Foundation

public enum UIStandardScan {
    public static let allowMarker = "ui-standard:allow"

    /// Files that draw their own palette on purpose (code, graph lanes).
    public static let exempt: Set<String> = [
        "SyntaxHighlighter.swift", "RegexHighlighter.swift", "FileTypeIcons.swift",
        "BrainShaders.swift", "SymbolsIconMap.swift", "SymbolsIcon.swift",
    ]

    public static func smallTextViolations(in sources: [String: String]) -> [String] {
        scan(sources) { lines, i in
            let line = lines[i]
            guard matches(line, #"\.font\(\.(caption2?|footnote)\b"#)
                    || matches(line, #"\.font\(\.system\(size:\s*(?:[0-9]|10)(?:\.[0-9]+)?\s*[,)]"#) else { return false }
            return !fontIsOnGlyph(lines, i)
        }
    }

    public static func lowContrastViolations(in sources: [String: String]) -> [String] {
        scan(sources) { lines, i in
            matches(lines[i], #"foreground(?:Style|Color)\(\s*(?:Color)?\.(?:secondary|tertiary|orange|red|green|blue|yellow|purple)\b"#)
        }
    }

    /// Whether the font at `lines[i]` belongs to an SF Symbol: walk up the
    /// modifier chain to the view it modifies.
    static func fontIsOnGlyph(_ lines: [String], _ i: Int) -> Bool {
        if let onSameLine = lines[i].range(of: ".font(") {
            let head = String(lines[i][lines[i].startIndex..<onSameLine.lowerBound])
            if head.contains("Image(") { return true }
            if head.contains("Text(") || head.contains("Label(") { return false }
        }
        var j = i - 1
        while j >= 0 {
            let t = lines[j].trimmingCharacters(in: .whitespaces)
            if t.hasPrefix(".") || t.hasPrefix("//") || t.hasPrefix(")") || t.isEmpty { j -= 1; continue }
            return t.contains("Image(")
        }
        return false
    }

    private static func matches(_ s: String, _ pattern: String) -> Bool {
        s.range(of: pattern, options: .regularExpression) != nil
    }

    private static func scan(_ sources: [String: String],
                             _ isViolation: ([String], Int) -> Bool) -> [String] {
        var out: [String] = []
        for (name, source) in sources where !exempt.contains(name) {
            let lines = source.components(separatedBy: "\n")
            for i in lines.indices {
                let t = lines[i].trimmingCharacters(in: .whitespaces)
                if t.hasPrefix("//") || lines[i].contains(allowMarker) { continue }
                if isViolation(lines, i) { out.append("\(name):\(i + 1)") }
            }
        }
        return out.sorted()
    }
}
