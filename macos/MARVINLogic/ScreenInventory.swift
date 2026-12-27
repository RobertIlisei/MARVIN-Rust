// ScreenInventory — every view type in the app is named in
// docs/design/screen-inventory.md (ADR-0149).
//
// The inventory is the work list for the UI overhaul and the answer to "did we
// look at this screen". A list kept by hand goes stale with the first new
// sheet, so the test runner reads the sources and fails on a `View` or `NSView`
// type the document does not name. It checks presence, not the quality of the
// row: that stays a review.

import Foundation

public enum ScreenInventory {
    /// Superclasses and protocols whose conformers put pixels on screen.
    private static let viewBases = "View|NSViewRepresentable|NSViewControllerRepresentable|NSView|NSTextView|NSRulerView|NSPanel|NSWindow"

    /// Names of the view types a source file declares.
    public static func viewTypes(in source: String) -> [String] {
        // `struct Name<T: View>: View` — the generic clause is skipped first, so
        // a constraint inside it is not mistaken for the conformance.
        let pattern = #"(?m)^[^\n/"]*\b(?:struct|class)\s+([A-Za-z0-9_]+)(?:<[^>]*>)?\s*:[^{\n]*\b(?:"#
            + viewBases + #")\b[^{\n]*\{"#
        guard let re = try? NSRegularExpression(pattern: pattern) else { return [] }
        let range = NSRange(source.startIndex..., in: source)
        return re.matches(in: source, range: range).compactMap {
            Range($0.range(at: 1), in: source).map { String(source[$0]) }
        }
    }

    /// The types `inventory` does not name as a whole word, sorted.
    public static func missing(types: [String], inventory: String) -> [String] {
        let words = Set(inventory.split { !($0.isLetter || $0.isNumber || $0 == "_") }.map(String.init))
        return Array(Set(types).subtracting(words)).sorted()
    }
}
