// LookalikeLetters — a Cyrillic "а" in a host or a path is drawn like the Latin
// one and is another address. Only a word that mixes them is named: a whole
// word in another alphabet is a word, and Romanian letters are Latin.

import Foundation

enum LookalikeLetters {
    /// The words that mix alphabets, and those of them inside a web address.
    static func words(in text: String) -> (all: [String], inAddresses: [String]) {
        guard text.unicodeScalars.contains(where: isForeign) else { return ([], []) }
        var all: [String] = [], inAddresses: [String] = []
        for part in text.split(whereSeparator: \.isWhitespace) {
            guard part.unicodeScalars.contains(where: isForeign) else { continue }
            // A host is named whole, and its parts not again.
            let host = host(of: part).flatMap { mixes($0.unicodeScalars) ? $0 : nil }
            let found = [host].compactMap(\.self) + part.split { !$0.isLetter && !$0.isNumber }
                .filter { mixes($0.unicodeScalars) && host?.contains($0) != true }.map(String.init)
            all += found.filter { !all.contains($0) }
            if part.contains("://") { inAddresses += found.filter { !inAddresses.contains($0) } }
        }
        return (all, inAddresses)
    }

    /// In an address the parts between the dots belong together: "раураl.com".
    private static func host(of part: Substring) -> String? {
        guard let start = part.range(of: "://") else { return nil }
        let host = part[start.upperBound...].prefix { !"/?#:\"'".contains($0) }
        return host.contains(".") ? String(host) : nil
    }

    private static func mixes(_ word: some Sequence<Unicode.Scalar>) -> Bool {
        var latin = false, foreign = false
        for c in word { if isForeign(c) { foreign = true } else if c.properties.isAlphabetic { latin = true } }
        return latin && foreign
    }

    /// Cyrillic, Armenian and Cherokee, the wide and the mathematical letters,
    /// and the Greek ones with a Latin twin: "Δt" and "μs" mislead nobody.
    private static func isForeign(_ c: Unicode.Scalar) -> Bool {
        switch c.value {
        case 0x400...0x52F, 0x530...0x58F, 0x13A0...0x13FF, 0x1C80...0x1C8F, 0xA640...0xA69F, 0xAB70...0xABBF, 0xFF21...0xFF3A, 0xFF41...0xFF5A, 0x1D400...0x1D7FF: return true
        case 0x370...0x3FF: return "ΑΒΕΖΗΙΚΜΝΟΡΤΥΧανικορυχγ".unicodeScalars.contains(c)
        default: return false
        }
    }
}
