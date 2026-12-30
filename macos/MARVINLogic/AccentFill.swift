// AccentFill — a button in the person's accent colour, with text that can always
// be read: white on the full colour, or the colour itself on a light wash of it.
//
// The accent is theirs to choose, so no colour here can be checked by hand: white
// on the system's yellow is 1.5:1, and on its default blue just under 4.5. The
// fill keeps the hue and gets darker until white reaches the ratio; words on a
// wash keep the hue and move away from the surface until they do.

import Foundation

public enum AccentFill {
    public static let ratio = 4.5

    /// sRGB, 0 to 1.
    public static func forWhiteText(red: Double, green: Double, blue: Double) -> (red: Double, green: Double, blue: Double) {
        var k = 1.0
        while k > 0, contrastOnWhite(red * k, green * k, blue * k) < ratio { k -= 0.01 }
        return (red * k, green * k, blue * k)
    }

    /// How much of the colour lies under a chip's words. Pressed, a chip is deeper for a moment.
    public static let washAtRest = 0.15, washHovered = 0.24, washPressed = 0.32

    /// The colour for words on a wash of `hex`: itself when it reads there, on
    /// every surface, at rest and under the pointer; else lighter in the dark
    /// appearance and darker in the light one, no further than it has to be.
    public static func onWash(_ hex: String, dark: Bool) -> String {
        let under = UIPalette.surfaces.flatMap { _, s in [washAtRest, washHovered].map { mix(hex, dark ? s.dark : s.light, $0) } }
        for step in 0...100 {
            let words = mix(dark ? "FFFFFF" : "000000", hex, Double(step) / 100)
            if under.allSatisfy({ ContrastRatio.ratio(words, $0) >= ratio }) { return words }
        }
        return dark ? "FFFFFF" : "000000"
    }

    /// `hex` at `opacity` over a surface.
    public static func washed(_ hex: String, over surface: String, _ opacity: Double) -> String { mix(hex, surface, opacity) }

    /// `share` of `a`, the rest of `b`.
    private static func mix(_ a: String, _ b: String, _ share: Double) -> String {
        let x = UInt32(a, radix: 16) ?? 0, y = UInt32(b, radix: 16) ?? 0
        let parts = [UInt32(16), 8, 0].map { shift -> Int in
            let p = Double((x >> shift) & 0xFF), q = Double((y >> shift) & 0xFF)
            return Int((p * share + q * (1 - share)).rounded())
        }
        return String(format: "%02X%02X%02X", parts[0], parts[1], parts[2])
    }

    public static func contrastOnWhite(_ r: Double, _ g: Double, _ b: Double) -> Double {
        func linear(_ v: Double) -> Double { v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4) }
        return 1.05 / (0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b) + 0.05)
    }
}
