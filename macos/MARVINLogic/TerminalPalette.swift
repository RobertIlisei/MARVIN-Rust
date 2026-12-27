// TerminalPalette — the 16 ANSI colours the terminal uses on a light background
// (UI audit 2026-12-27, finding 18).
//
// SwiftTerm's default palette is drawn for a black screen: on white its yellow,
// cyan and "white" are close to invisible. In dark the default stays; in light
// these replace it. Every one is text on white at 4.5:1 or better, "white"
// included, because programs use it as a text colour far more than as a fill.
// Pure values, so the contrast is test-pinned.

import Foundation

public enum TerminalPalette {
    public struct RGB: Equatable, Sendable {
        public let red, green, blue: UInt8
        public init(_ hex: UInt32) {
            red = UInt8((hex >> 16) & 0xFF)
            green = UInt8((hex >> 8) & 0xFF)
            blue = UInt8(hex & 0xFF)
        }

        /// WCAG contrast against white.
        public var contrastOnWhite: Double {
            func linear(_ c: UInt8) -> Double {
                let v = Double(c) / 255
                return v <= 0.04045 ? v / 12.92 : pow((v + 0.055) / 1.055, 2.4)
            }
            let luminance = 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
            return 1.05 / (luminance + 0.05)
        }
    }

    /// ANSI order: black, red, green, yellow, blue, magenta, cyan, white, then
    /// the bright eight in the same order.
    public static let light: [RGB] = [
        0x000000, 0xB00020, 0x1B6E2E, 0x7A5B00, 0x0A4FC2, 0x8E1F8E, 0x006A75, 0x5C5C5C,
        0x6B6B6B, 0xC62828, 0x22772F, 0x835F00, 0x1A62D0, 0xA52FA5, 0x007682, 0x2E2E2E,
    ].map(RGB.init)
}
