// PanelLayout — the numbers behind the Project Backlog and Plans windows: where
// a window opens, and what the backlog shows at which width. Pure, so every
// step is tested without a window.

import CoreGraphics
import Foundation

/// The place and size of a window that remembers both.
public enum PanelFrame {
    public static func encode(_ f: CGRect) -> String {
        [f.minX, f.minY, f.width, f.height].map { String(Int($0.rounded())) }.joined(separator: ",")
    }

    public static func decode(_ raw: String) -> CGRect? {
        let n = raw.split(separator: ",").compactMap { Double($0) }.filter { $0.isFinite && abs($0) < 100_000 }
        guard n.count == 4, n[2] > 0, n[3] > 0 else { return nil }
        return CGRect(x: n[0], y: n[1], width: n[2], height: n[3])
    }

    /// Where to open: as it was left, moved and shrunk into the screen it was
    /// on; or, without a usable memory, `ideal` centred on the window it was
    /// asked from. Never under `least`, always wholly on one screen unless the
    /// screen itself is smaller than `least`; then the title bar stays on it.
    ///
    /// `screens`: the parts a window may use (without menu bar and Dock), the
    /// main screen first.
    public static func opening(saved: String?, screens: [CGRect], over owner: CGRect?, ideal: CGSize, least: CGSize) -> CGRect {
        let remembered = saved.flatMap(decode)
        guard let first = screens.first else {
            return remembered ?? CGRect(origin: .zero, size: ideal)
        }
        func home(of f: CGRect?) -> CGRect? {
            guard let f else { return nil }
            func shared(_ s: CGRect) -> CGFloat { let i = s.intersection(f); return i.isNull ? 0 : i.width * i.height }
            return screens.max { shared($0) < shared($1) }.flatMap { shared($0) > 0 ? $0 : nil }
        }
        if let remembered, let screen = home(of: remembered) {
            return fitted(remembered, in: screen, least: least)
        }
        let screen = home(of: owner) ?? first
        // A first window leaves some of the screen to be seen around it.
        let size = remembered?.size ?? CGSize(width: min(ideal.width, screen.width * 0.9), height: min(ideal.height, screen.height * 0.9))
        let centre = home(of: owner) == nil ? screen : owner!
        return fitted(CGRect(x: centre.midX - size.width / 2, y: centre.midY - size.height / 2, width: size.width, height: size.height),
                      in: screen, least: least)
    }

    /// `f` at no less than `least`, with its top left corner kept, or whichever
    /// edge stays where it is in `old`: a hand that drags the left or the top edge
    /// past the minimum would move the window otherwise.
    public static func held(_ f: CGRect, least: CGSize, from old: CGRect? = nil) -> CGRect {
        let size = CGSize(width: max(f.width, least.width), height: max(f.height, least.height))
        func same(_ a: CGFloat, _ b: CGFloat) -> Bool { abs(a - b) < 0.01 }
        let right = old.map { same($0.maxX, f.maxX) && !same($0.minX, f.minX) } ?? false
        let bottom = old.map { same($0.minY, f.minY) && !same($0.maxY, f.maxY) } ?? false
        return CGRect(x: right ? f.maxX - size.width : f.minX, y: bottom ? f.minY : f.maxY - size.height, width: size.width, height: size.height)
    }

    private static func fitted(_ f: CGRect, in screen: CGRect, least: CGSize) -> CGRect {
        let width = max(min(f.width, screen.width), least.width)
        let height = max(min(f.height, screen.height), least.height)
        let x = max(min(f.minX, screen.maxX - width), screen.minX)
        // Whatever does not fit goes below: the title bar is what moves a window.
        let y = min(max(f.minY, screen.minY), screen.maxY - height)
        return CGRect(x: x, y: y, width: width, height: height).integral
    }
}

/// What the Project Backlog window shows at a width.
public enum BacklogWindowLayout {
    /// The smallest content the window has. Everything it shows fits in it.
    public static let least = CGSize(width: 480, height: 400)
    public static let ideal = CGSize(width: 1080, height: 720)

    public static let leastList: Double = 300
    public static let leastDetail: Double = 340
    public static let usualList: Double = 380
    public static let divider: Double = 1

    /// List and detail side by side; under this width the detail takes the
    /// place of the list.
    public static func isSplit(width: Double) -> Bool { width >= leastList + divider + leastDetail }

    /// The list's width: what the person chose, as far as both sides keep their
    /// minimum. The choice itself is not changed, so it is back when the window
    /// grows, and a growing window gives its room to the detail.
    public static func listWidth(chosen: Double, width: Double) -> Double {
        max(leastList, min(chosen, width - divider - leastDetail))
    }

    /// How much the toolbar says, from all of it to the least.
    public enum Toolbar: Int, CaseIterable, Sendable {
        /// The scopes side by side, the actions with their names.
        case names
        /// The actions as icons.
        case icons
        /// Sort, Group and Review in a "more" menu; the filter stays, its count matters.
        case more
        /// The scopes in one pop-up menu.
        case menu
    }

    /// The widths of the toolbar's parts as they are drawn.
    public struct ToolbarParts: Sendable {
        public var scopes: Double
        public var scopeMenu: Double
        /// The names of the four actions with their icons, and the icons alone.
        public var named: [Double]
        public var icons: [Double]
        public var filterIcon: Double
        public var moreIcon: Double

        public init(scopes: Double, scopeMenu: Double, named: [Double], icons: [Double], filterIcon: Double, moreIcon: Double) {
            (self.scopes, self.scopeMenu, self.named, self.icons) = (scopes, scopeMenu, named, icons)
            (self.filterIcon, self.moreIcon) = (filterIcon, moreIcon)
        }
    }

    public static let gap: Double = 10
    public static let margin: Double = 10
    /// The search field gives way last, and never under `leastSearch`.
    public static let leastSearch: Double = 130
    public static let usualSearch: Double = 220

    /// The least width at which a step shows all of its parts.
    public static func needed(_ step: Toolbar, _ p: ToolbarParts) -> Double {
        let parts: [Double]
        switch step {
        // The names are a luxury: they show while the search field has its usual width.
        case .names: parts = [p.scopes, usualSearch] + p.named
        case .icons: parts = [p.scopes, 160] + p.icons
        case .more: parts = [p.scopes, 160, p.filterIcon, p.moreIcon]
        case .menu: parts = [p.scopeMenu, leastSearch, p.filterIcon, p.moreIcon]
        }
        return parts.reduce(2 * margin) { $0 + $1.rounded(.up) } + Double(parts.count - 1) * gap
    }

    public static func toolbar(width: Double, _ parts: ToolbarParts) -> Toolbar {
        Toolbar.allCases.first { needed($0, parts) <= width } ?? .menu
    }

    /// Everything the window decides by its width. Most steps of a resize leave
    /// it as it is, and then nothing is built anew.
    public struct Arrangement: Equatable, Sendable {
        public let split: Bool
        public let toolbar: Toolbar
        /// The list's width beside the detail.
        public let list: Double

        public init(width: Double, _ parts: ToolbarParts, chosenList: Double) {
            split = BacklogWindowLayout.isSplit(width: width)
            toolbar = BacklogWindowLayout.toolbar(width: width, parts)
            list = split ? listWidth(chosen: chosenList, width: width) : 0
        }
    }
}
