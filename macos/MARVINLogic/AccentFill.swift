// AccentFill — a filled button in the person's accent colour, with white text
// that can always be read.
//
// The accent is theirs to choose, so no colour here can be checked by hand: white
// on the system's yellow is 1.5:1, and on its default blue just under 4.5. The
// fill keeps the hue and gets darker until white reaches the ratio.

import Foundation

public enum AccentFill {
    public static let ratio = 4.5

    /// sRGB, 0 to 1.
    public static func forWhiteText(red: Double, green: Double, blue: Double) -> (red: Double, green: Double, blue: Double) {
        var k = 1.0
        while k > 0, contrastOnWhite(red * k, green * k, blue * k) < ratio { k -= 0.01 }
        return (red * k, green * k, blue * k)
    }

    public static func contrastOnWhite(_ r: Double, _ g: Double, _ b: Double) -> Double {
        func linear(_ v: Double) -> Double { v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 1.05 / (0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b) + 0.05)
    }
}
