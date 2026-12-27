// UIStandard — the values of MARVIN's UI standard (ADR-0149), as data.
//
// Type, spacing, radii, icon sizes, the hit target and every text colour live
// here so `MARVINTests` can hold them: text never below 11 pt, every text
// colour at 4.5:1 or better on every surface it can sit on, in both
// appearances. `macos/MARVIN/MarvinTheme.swift` is the SwiftUI face of these
// numbers; `DESIGN.md` is the prose.

import Foundation

/// Point sizes. One scale for the whole app.
public enum UIType {
    /// Nothing a person has to read is smaller.
    public static let minimum: Double = 11

    /// A screen's one headline (startup, onboarding, welcome).
    public static let display: Double = 22
    /// A sheet's or window's title.
    public static let title: Double = 15
    /// A card or section headline; also the reading size.
    public static let body: Double = 13
    /// Rows, fields, controls.
    public static let label: Double = 12
    /// Metadata, hints, badges.
    public static let detail: Double = 11

    public static let all: [(String, Double)] = [
        ("display", display), ("title", title), ("body", body), ("label", label), ("detail", detail),
    ]
}

/// The gaps.
public enum UISpacing {
    public static let xxs: Double = 2
    public static let xs: Double = 4
    public static let s: Double = 6
    public static let m: Double = 8
    public static let l: Double = 12
    public static let xl: Double = 16
    public static let xxl: Double = 24
    /// The padding of a sheet.
    public static let sheet: Double = 20

    public static let scale = [xxs, xs, s, m, l, xl, xxl]
}

public enum UIRadius {
    /// Badges and status pills.
    public static let badge: Double = 3
    /// Buttons, chips, rows, fields.
    public static let chip: Double = 5
    /// Cards, notices, code blocks.
    public static let card: Double = 6
    /// Floating panels drawn inside the window.
    public static let panel: Double = 10
}

/// SF Symbol point sizes. A glyph is not text and may be smaller than 11.
public enum UIIcon {
    /// Disclosure chevrons, a clear mark inside a chip.
    public static let small: Double = 9
    /// A symbol beside a line of text, and icon buttons.
    public static let regular: Double = 12
    /// A symbol that leads a block.
    public static let large: Double = 16
    /// The one symbol of an empty state.
    public static let hero: Double = 28
}

public enum UIHit {
    /// The smallest square a pointer is asked to hit.
    public static let minimum: Double = 22
}

/// A colour as `RRGGBB` for each appearance.
public struct UIColorPair: Equatable, Sendable {
    public let light: String
    public let dark: String

    public init(light: String, dark: String) {
        self.light = light
        self.dark = dark
    }
}

public enum UIPalette {
    // Surfaces. The shell separates regions by hairlines, not by fill.
    public static let background = UIColorPair(light: "F3F3F3", dark: "181818")
    public static let panel = UIColorPair(light: "FFFFFF", dark: "1F1F1F")
    public static let elevated = UIColorPair(light: "F7F7F7", dark: "262626")
    public static let rowHover = UIColorPair(light: "F0F0F0", dark: "2A2D2E")
    public static let rowSelected = UIColorPair(light: "E4E6F1", dark: "37373D")
    public static let border = UIColorPair(light: "E5E5E5", dark: "2B2B2B")
    /// The edge of a control that has no fill of its own (3:1 on chrome).
    public static let controlBorder = UIColorPair(light: "8A8A8A", dark: "737373")

    // Text.
    public static let textPrimary = UIColorPair(light: "1F1F1F", dark: "D4D4D4")
    public static let textSecondary = UIColorPair(light: "5C5C5C", dark: "ABABAB")
    /// Disabled controls and decorative glyphs only; not a text colour.
    public static let textDisabled = UIColorPair(light: "9E9E9E", dark: "686868")

    // State, usable as text, glyph or (at low opacity) fill.
    public static let success = UIColorPair(light: "1E6E38", dark: "6BD18F")
    public static let warning = UIColorPair(light: "865000", dark: "F0A94E")
    public static let danger = UIColorPair(light: "B0301E", dark: "FF8D80")
    public static let info = UIColorPair(light: "0A58A6", dark: "75BBFF")
    /// Plans and plan approval.
    public static let plan = UIColorPair(light: "7332AE", dark: "C9A0F5")

    public static let surfaces: [(String, UIColorPair)] = [
        ("background", background), ("panel", panel), ("elevated", elevated),
        ("rowHover", rowHover), ("rowSelected", rowSelected),
    ]

    /// Every colour that may carry text.
    public static let textColors: [(String, UIColorPair)] = [
        ("textPrimary", textPrimary), ("textSecondary", textSecondary), ("success", success),
        ("warning", warning), ("danger", danger), ("info", info), ("plan", plan),
    ]
}
