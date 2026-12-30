import AppKit
import MARVINLogic
import SwiftUI

/// Flat, minimal shell palette (Antigravity-redesign pass, roadmap
/// 2026-08-29). Fixed per appearance rather than derived from the system
/// window/accent colors the rest of AppKit uses — that's what makes system
/// chrome look "adaptive" instead of deliberately designed. Adaptive across
/// light/dark via the same `NSColor(name:dynamicProvider:)` mechanism every
/// system semantic color (`.windowBackgroundColor` etc.) uses internally, so
/// it tracks `preferredColorScheme` / system appearance the same way.
///
/// The dark values are sampled from Antigravity's own chrome: sidebar
/// `#181818`, editor `#1F1F1F`. The key design property is that these are
/// CLOSE — the eye separates regions by hairline borders, not by fill
/// contrast. The first cut of this file used `#0D0D0F` / `#111113`, which
/// read as "very dark and weird" precisely because it over-separated.
enum MarvinTheme {
    // Values: `MARVINLogic/UIStandard.swift` (tested for contrast). Prose:
    // DESIGN.md and ADR-0149.

    /// Sidebar / rail / chrome-strip fill — the darker of the two surfaces.
    static let background = Color(nsColor: backgroundNSColor)
    /// Same fill as `NSColor`, for AppKit-level hooks (`NSWindow.backgroundColor`
    /// so live split-view resizes never expose the system window fill).
    static let backgroundNSColor = adaptiveNS(UIPalette.background)
    /// Editor / chat / content fill — very slightly lighter than
    /// `background`. Every "content" region (file viewer body, chat
    /// messages, code blocks) sits on this.
    static let panel = adaptive(UIPalette.panel)
    /// One step above `panel` — used for inset surfaces on the content
    /// (code blocks, the input box, cards) so they lift very slightly.
    static let elevated = Color(nsColor: elevatedNSColor)
    /// Same, as `NSColor` — the hover tooltip is an AppKit panel.
    static let elevatedNSColor = adaptiveNS(UIPalette.elevated)
    /// Hairline divider / border color. Low-contrast on purpose.
    static let border = Color(nsColor: borderNSColor)
    /// Same, as `NSColor` — the split-view divider is drawn with AppKit.
    static let borderNSColor = adaptiveNS(UIPalette.border)
    /// The edge of a control that has no fill of its own.
    static let controlBorder = adaptive(UIPalette.controlBorder)

    /// Primary text.
    static let textPrimary = Color(nsColor: textPrimaryNSColor)
    /// Same, as `NSColor` — for AppKit-drawn surfaces (the hover tooltip).
    static let textPrimaryNSColor = adaptiveNS(UIPalette.textPrimary)
    /// Secondary text: metadata, hints, captions. There is no third grey for
    /// text — a third one could not reach 4.5:1 (ADR-0149).
    static let textMuted = Color(nsColor: textMutedNSColor)
    static let textMutedNSColor = adaptiveNS(UIPalette.textSecondary)
    /// Disabled controls and decorative glyphs only; never words.
    static let textDisabled = adaptive(UIPalette.textDisabled)

    /// State colours, readable as text in both appearances.
    static let success = Color(nsColor: successNSColor)
    static let successNSColor = adaptiveNS(UIPalette.success)
    static let warning = Color(nsColor: warningNSColor)
    static let warningNSColor = adaptiveNS(UIPalette.warning)
    static let danger = Color(nsColor: dangerNSColor)
    static let dangerNSColor = adaptiveNS(UIPalette.danger)
    static let info = adaptive(UIPalette.info)
    static let plan = adaptive(UIPalette.plan)

    /// A colour as words on a wash of itself (a chip): the same hue, moved until
    /// it reads at 4.5:1. Made on each draw, not stored: the accent can change
    /// while the app runs.
    static func onWash(_ color: Color) -> Color { Color(nsColor: onWash(NSColor(color))) }
    static func onWash(_ color: NSColor) -> NSColor {
        NSColor(name: nil) { appearance in
            var hex: String?
            appearance.performAsCurrentDrawingAppearance { hex = color.hex }
            guard let hex else { return color }
            return NSColor(hex: AccentFill.onWash(hex, dark: appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua))
        }
    }

    /// The accent as words, with or without a wash. A symbol, a fill and a ring
    /// take `Color.accentColor`.
    static var accentText: Color { Color(nsColor: accentTextNSColor) }
    static var accentTextNSColor: NSColor { onWash(NSColor.controlAccentColor) }

    /// Selection / hover fill on rows. Pressed is `rowSelected`.
    static let rowSelected = adaptive(UIPalette.rowSelected)
    static let rowHover = adaptive(UIPalette.rowHover)
    /// A disabled control that is not a native one.
    static let disabledOpacity: Double = 0.45

    /// The one shared timing curve for pane show/hide, tab switches, and
    /// state changes that used to snap. Antigravity's transitions are
    /// short and unfussy — a 180ms ease-out reads as "smooth" without
    /// ever feeling like the app is waiting on itself.
    static let transition: Animation = .easeOut(duration: 0.18)

    /// Height of a pane's title row (the project-name strip above the
    /// file tree). Shared with the activity rail so its first icon centres on
    /// the row, the way VS Code / Antigravity line the two up — the user read
    /// an 8pt rail offset against a 38pt header as "buttons not aligned to the
    /// top bar" (2026-08-29).
    static let paneHeaderHeight: CGFloat = 38

    /// Corner radii (ADR-0114, extended by ADR-0149).
    enum Radius {
        /// Count capsules, status pills, anything holding one short token.
        static let badge = CGFloat(UIRadius.badge)
        /// Buttons, chips, rows — anything a pointer targets.
        static let chip = CGFloat(UIRadius.chip)
        /// Notices, grouped blocks, anything holding a paragraph.
        static let card = CGFloat(UIRadius.card)
        /// Floating panels drawn inside the window.
        static let panel = CGFloat(UIRadius.panel)
    }

    static func adaptive(_ pair: UIColorPair) -> Color {
        Color(nsColor: adaptiveNS(pair))
    }

    static func adaptiveNS(_ pair: UIColorPair) -> NSColor {
        adaptiveNS(dark: pair.dark, light: pair.light)
    }

    static func adaptive(dark: String, light: String) -> Color {
        Color(nsColor: adaptiveNS(dark: dark, light: light))
    }

    private static func adaptiveNS(dark: String, light: String) -> NSColor {
        NSColor(name: nil) { appearance in
            let isDark = appearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
            return NSColor(hex: isDark ? dark : light)
        }
    }
}

/// The type scale (ADR-0149). SF Pro and SF Mono; nothing below 11 pt is text.
enum MarvinFont {
    /// A screen's one headline.
    static let display = Font.system(size: UIType.display, weight: .semibold)
    /// A sheet's or window's title.
    static let title = Font.system(size: UIType.title, weight: .semibold)
    /// A card or section headline.
    static let headline = Font.system(size: UIType.body, weight: .semibold)
    /// Reading text.
    static let body = Font.system(size: UIType.body)
    /// Rows, fields, controls.
    static let label = Font.system(size: UIType.label)
    /// Metadata, hints, badges. The floor.
    static let detail = Font.system(size: UIType.detail)
    static let code = Font.system(size: UIType.label, design: .monospaced)
    static let codeSmall = Font.system(size: UIType.detail, design: .monospaced)
}

/// The gaps (ADR-0149).
enum MarvinSpace {
    static let xxs = CGFloat(UISpacing.xxs)
    static let xs = CGFloat(UISpacing.xs)
    static let s = CGFloat(UISpacing.s)
    static let m = CGFloat(UISpacing.m)
    static let l = CGFloat(UISpacing.l)
    static let xl = CGFloat(UISpacing.xl)
    static let xxl = CGFloat(UISpacing.xxl)
    static let sheet = CGFloat(UISpacing.sheet)
}

/// SF Symbol sizes and the smallest pointer target (ADR-0149).
enum MarvinIcon {
    static let small = CGFloat(UIIcon.small)
    static let regular = CGFloat(UIIcon.regular)
    static let large = CGFloat(UIIcon.large)
    static let hero = CGFloat(UIIcon.hero)
    static let hitMinimum = CGFloat(UIHit.minimum)
}

private extension NSColor {
    /// Minimal 6-digit hex parser — only what MarvinTheme's literals need.
    convenience init(hex: String) {
        var s = hex
        if s.hasPrefix("#") { s.removeFirst() }
        var v: UInt64 = 0
        Scanner(string: s).scanHexInt64(&v)
        let r = CGFloat((v >> 16) & 0xFF) / 255
        let g = CGFloat((v >> 8) & 0xFF) / 255
        let b = CGFloat(v & 0xFF) / 255
        self.init(srgbRed: r, green: g, blue: b, alpha: 1)
    }

    var hex: String? {
        guard let c = usingColorSpace(.sRGB) else { return nil }
        return String(format: "%02X%02X%02X", Int((c.redComponent * 255).rounded()), Int((c.greenComponent * 255).rounded()), Int((c.blueComponent * 255).rounded()))
    }
}

/// Hairline separator in the MARVIN palette.
///
/// SwiftUI's `Divider()` paints `NSColor.separatorColor` — a translucent white
/// in dark mode that reads noticeably LIGHTER than the `MarvinTheme.border`
/// hairlines drawn by hand, and lighter again than the near-black AppKit
/// split-view divider. Three separator colours in one window was the
/// "some are black, some are grey" report of 2026-08-29.
///
/// Wrapping rather than replacing `Divider` keeps its one genuinely useful
/// behaviour: it is orientation-aware, drawing horizontally inside a `VStack`
/// and vertically inside an `HStack`. A fixed-size `Rectangle` would have to
/// pick one and be wrong half the time.
@MainActor struct MarvinDivider: View {
    var body: some View {
        Divider().overlay(MarvinTheme.border)
    }
}
