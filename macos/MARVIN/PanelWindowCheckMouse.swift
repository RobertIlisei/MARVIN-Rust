// PanelWindowCheckMouse — the window check with a mouse: events posted to the
// app's own queue and handed out by `NSApp.sendEvent`, as those of a real mouse
// are. The pointer itself is never moved.

import AppKit
import MARVINLogic
import SwiftUI

extension PanelWindowCheck {
    // MARK: - The mouse

    private static var number = 0

    private static func post(_ type: NSEvent.EventType, _ window: NSWindow, _ p: NSPoint, clicks: Int = 1, _ keys: NSEvent.ModifierFlags = []) {
        number += 1
        let event = NSEvent.mouseEvent(with: type, location: p, modifierFlags: keys, timestamp: ProcessInfo.processInfo.systemUptime,
                                       windowNumber: window.windowNumber, context: nil, eventNumber: number, clickCount: clicks,
                                       pressure: type == .leftMouseUp || type == .mouseMoved ? 0 : 1)!
        NSApp.postEvent(event, atStart: false)
    }

    /// Hands out what waits, all of it: a late click would land on whatever lies there by then.
    /// A list follows the mouse in a loop of its own, which takes the rest from the same queue.
    private static func pump(_ seconds: TimeInterval = 0.02) {
        while let event = NSApp.nextEvent(matching: .any, until: Date().addingTimeInterval(0.05), inMode: .default, dequeue: true) {
            NSApp.sendEvent(event)
        }
        spin(seconds)
    }

    /// `p` in the window, from its lower left corner.
    /// `held`: a finger on a button takes about a tenth of a second, a tap on a trackpad nothing.
    private static func click(_ window: NSWindow, _ p: NSPoint, times: Int = 1, held: TimeInterval = 0, _ keys: NSEvent.ModifierFlags = []) {
        // A menu opens on the display, wherever its window is.
        let at = window.convertPoint(toScreen: p)
        if let menu = elements(in: window).first(where: { ["AXPopUpButton", "AXMenuButton"].contains($0.role) && $0.frame.insetBy(dx: -4, dy: -4).contains(at) }) {
            return expect("mouse: no click on a menu", false, "at \(p) lies \u{201C}\(menu.label)\u{201D} \(menu.frame), window \(window.frame)")
        }
        for n in 1...times {
            post(.leftMouseDown, window, p, clicks: n, keys)
            guard held > 0 else { post(.leftMouseUp, window, p, clicks: n, keys); continue }
            // The list may be following the mouse by then, in a loop that ends with this.
            let up = Timer(timeInterval: held, repeats: false) { _ in MainActor.assumeIsolated { post(.leftMouseUp, window, p, clicks: n, keys) } }
            RunLoop.main.add(up, forMode: .common)
            pump(held + 0.05)
        }
        pump(0.5)
    }

    private static func drag(_ window: NSWindow, from: NSPoint, by dx: CGFloat, during: () -> Void = {}) {
        post(.leftMouseDown, window, from)
        pump()
        for step in 1...10 {
            post(.leftMouseDragged, window, NSPoint(x: from.x + dx * CGFloat(step) / 10, y: from.y))
            pump()
            during()
        }
        post(.leftMouseUp, window, NSPoint(x: from.x + dx, y: from.y))
        pump(0.3)
    }

    /// An app without a place in the Dock is never active, and AppKit then keeps a
    /// click from every view that does not take a first one: rows and dividers.
    private static func actActive() {
        let block: @convention(block) (NSApplication) -> Bool = { _ in true }
        if let method = class_getInstanceMethod(NSApplication.self, #selector(getter: NSApplication.isActive)) {
            method_setImplementation(method, imp_implementationWithBlock(block))
        }
    }

    /// Who gets a click there, for a check that fails.
    static func who(_ window: NSWindow, _ p: NSPoint) -> String {
        guard let frame = window.contentView?.superview else { return "no window" }
        var view = frame.hitTest(frame.convert(p, from: nil)), chain: [String] = []
        while let v = view, chain.count < 7 {
            chain.append("\(String(describing: type(of: v)).prefix(40))\(v.acceptsFirstMouse(for: nil) ? "+" : "-")\(v.gestureRecognizers.isEmpty ? "" : " g\(v.gestureRecognizers.count)")")
            view = v.superview
        }
        return chain.joined(separator: " < ")
    }

    // MARK: - Where things are

    private static func middle(_ e: Element, _ window: NSWindow) -> NSPoint {
        window.convertPoint(fromScreen: NSPoint(x: e.frame.midX, y: e.frame.midY))
    }

    /// The row as it lies in the window.
    private static func row(_ window: NSWindow, _ n: Int) -> NSRect {
        guard let table = table(window) else { return .zero }
        return table.convert(table.rect(ofRow: n), to: nil)
    }

    private static func isOpen(_ window: NSWindow) -> Bool { named(window, "Back to the list") != nil && named(window, "Edit") != nil }

    // MARK: - The checks

    static func mouse() {
        actActive()
        // The first look at the queue starts the app's events.
        pump()
        var menus = 0
        let watch = NotificationCenter.default.addObserver(forName: NSMenu.didBeginTrackingNotification, object: nil, queue: nil) { note in
            menus += 1
            (note.object as? NSMenu)?.cancelTrackingWithoutAnimation()
        }
        defer {
            NotificationCenter.default.removeObserver(watch)
            expect("mouse: no menu opened", menus == 0, "\(menus)")
        }
        guard let window = PanelWindow.backlog.window else { return expect("the backlog has a window", false) }
        narrow(window)
        wide(window)
        divider(window)
        edges(window)
    }

    private static func narrow(_ window: NSWindow) {
        ask(window, NSSize(width: 480, height: 640))
        if isOpen(window) { click(window, middle(named(window, "Back to the list")!, window)) }
        guard let table = table(window), let scroll = table.enclosingScrollView else { return expect("there is a list", false) }
        table.deselectAll(nil)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 700))
        scroll.reflectScrolledClipView(scroll.contentView)
        spin(0.4)
        // Items, not the heading of a group: headings are lower.
        let seen = table.rows(in: table.visibleRect)
        let n = (seen.location + 2..<seen.location + 9).first { i in (i...i + 4).allSatisfy { table.rect(ofRow: $0).height > 32 } } ?? 0
        let place = scroll.contentView.bounds.minY
        expect("mouse, narrow: the list is scrolled", place > 600 && n > 10, "\(place), row \(n)")
        let r = row(window, n)
        let spots: [(String, NSPoint)] = [
            ("its title", NSPoint(x: r.minX + 120, y: r.midY + 6)), ("its second line", NSPoint(x: r.minX + 60, y: r.midY - 8)),
            ("its severity sign", NSPoint(x: r.minX + 22, y: r.midY)), ("the room over its title", NSPoint(x: r.minX + 120, y: r.maxY - 2)),
            ("the room after its title", NSPoint(x: r.minX + 340, y: r.midY + 6)),
        ]
        for (what, spot, held) in spots.flatMap({ [($0.0 + ", tapped,", $0.1, 0), ($0.0 + ", pressed,", $0.1, 0.1)] }) as [(String, NSPoint, TimeInterval)] {
            click(window, spot, held: held)
            expect("mouse, narrow: a click on \(what) opens the item", isOpen(window) && table.selectedRow == n,
                   "open: \(isOpen(window)), row \(table.selectedRow) of \(n), \(who(window, spot))")
            if let back = named(window, "Back to the list") { click(window, middle(back, window)) }
            expect("mouse, narrow: a click on Back returns to the same place", !isOpen(window) && scroll.window === window && scroll.contentView.bounds.minY == place,
                   "open: \(isOpen(window)), \(scroll.contentView.bounds.minY) from \(place)")
            table.deselectAll(nil)
            spin(0.1)
        }

        // The heading of a group folds or does nothing: it is no item.
        if let heading = (0..<table.numberOfRows).first(where: { table.rect(ofRow: $0).height <= 32 && table.rect(ofRow: $0).minY > place }) {
            let r = row(window, heading)
            for x in [r.midX, r.maxX - 60] {
                click(window, NSPoint(x: x, y: r.midY))
                expect("mouse, narrow: a click on a heading selects nothing", table.selectedRow == -1, "row \(table.selectedRow), heading \(heading), x \(x)")
                table.deselectAll(nil)
                spin(0.1)
            }
        } else { expect("mouse, narrow: a group has a heading", false) }
        // Keys that add to the selection do that, and open nothing.
        func on(_ i: Int) -> NSPoint { let r = row(window, i); return NSPoint(x: r.minX + 120, y: r.midY) }
        click(window, on(n))
        if let back = named(window, "Back to the list") { click(window, middle(back, window)) }
        click(window, on(n + 2), .command)
        expect("mouse, narrow: Command adds an item", !isOpen(window) && table.selectedRowIndexes == [n, n + 2], "\(Array(table.selectedRowIndexes)) from \(n)")
        click(window, on(n + 4), .shift)
        expect("mouse, narrow: Shift takes all up to an item", !isOpen(window) && table.selectedRowIndexes == IndexSet(n...n + 4), "\(Array(table.selectedRowIndexes)) from \(n)")
        click(window, on(n + 1))
        expect("mouse, narrow: a click without keys opens one again", isOpen(window) && table.selectedRowIndexes == [n + 1], "\(Array(table.selectedRowIndexes)) from \(n)")
        if let back = named(window, "Back to the list") { click(window, middle(back, window)) }

        func button(_ prefix: String) -> Element? {
            let list = window.convertToScreen(scroll.convert(scroll.bounds, to: nil))
            return elements(in: window).first { $0.role == "AXButton" && $0.label.hasPrefix(prefix) && list.insetBy(dx: 0, dy: 20).contains($0.frame) }
        }
        PanelRequests.shared.promotion = nil
        sent.value = ""
        if let plan = button("Promote to plan: ") {
            click(window, middle(plan, window))
            let asked = PanelRequests.shared.promotion?.item.title ?? "nothing"
            expect("mouse, narrow: a click on Plan hands over that item", plan.label.hasSuffix(asked), "\(asked) for \(plan.label)")
            expect("mouse, narrow: and does only that", !isOpen(window) && sent.value.isEmpty && scroll.contentView.bounds.minY == place,
                   "open: \(isOpen(window)), sent: \(sent.value), at \(scroll.contentView.bounds.minY)")
        } else { expect("mouse, narrow: a row has a Plan button", false) }
        PanelRequests.shared.promotion = nil

        PanelRequests.openBacklog(review: true)
        spin(1)
        sent.value = ""
        if let keep = elements(in: window).first(where: { $0.role == "AXButton" && $0.scrolls && $0.label.hasPrefix("Keep") }) {
            click(window, middle(keep, window))
            expect("mouse, narrow: a click on Keep changes one item", sent.value == "PATCH /api/backlog\n", sent.value)
            expect("mouse, narrow: and does only that", !isOpen(window) && PanelRequests.shared.promotion == nil, "open: \(isOpen(window))")
        } else { expect("mouse, narrow: a row has a Keep button", false) }
        PanelWindow.backlog.close()
        PanelRequests.openBacklog()
        spin(1.5)
    }

    private static func wide(_ old: NSWindow) {
        guard let window = PanelWindow.backlog.window else { return }
        ask(window, NSSize(width: 940, height: 640))
        guard let table = table(window) else { return expect("there is a list", false) }
        for n in [3, 5] {
            let r = row(window, n)
            click(window, NSPoint(x: r.minX + 120, y: r.midY + 6))
            expect("mouse, wide: a click selects row \(n) and shows it beside the list",
                   table.selectedRow == n && named(window, "Edit") != nil && named(window, "Back to the list") == nil, "row \(table.selectedRow)")
        }
    }

    private static func divider(_ old: NSWindow) {
        guard let window = PanelWindow.backlog.window else { return }
        func line() -> CGFloat { named(window, "Resize the list").map { middle($0, window).x } ?? -1 }
        func grip(_ dx: CGFloat = 0) -> NSPoint { NSPoint(x: line() + dx, y: 300) }
        let least = CGFloat(BacklogWindowLayout.leastList), most = 940 - BacklogWindowLayout.divider - BacklogWindowLayout.leastDetail
        click(window, grip(), times: 2)
        let usual = line()
        expect("mouse, divider: a double click sets the usual width", abs(usual - CGFloat(BacklogWindowLayout.usualList)) < 1, "\(usual)")
        var last = usual, back = 0
        drag(window, from: grip(), by: 100) { if line() < last { back += 1 }; last = line() }
        expect("mouse, divider: it follows to the right", abs(line() - usual - 100) < 1 && back == 0, "\(line()) from \(usual), back \(back) times")
        drag(window, from: grip(), by: -60)
        expect("mouse, divider: and to the left", abs(line() - usual - 40) < 1, "\(line()) from \(usual)")
        drag(window, from: grip(), by: -400)
        expect("mouse, divider: it stops at the list's minimum", abs(line() - least) < 1, "\(line())")
        drag(window, from: grip(), by: 700)
        expect("mouse, divider: it stops at the detail's minimum", abs(line() - CGFloat(most)) < 1, "\(line()), wanted \(most)")
        drag(window, from: grip(), by: -50)
        expect("mouse, divider: from there it moves at once", abs(line() - CGFloat(most) + 50) < 1, "\(line())")
        expect("mouse, divider: the width is remembered", abs(UserDefaults.standard.double(forKey: "marvin.backlog.listWidth") - Double(line())) < 1,
               "\(UserDefaults.standard.double(forKey: "marvin.backlog.listWidth"))")
        click(window, grip(), times: 2)
        expect("mouse, divider: a double click sets it back", abs(line() - usual) < 1, "\(line())")

        // Where a drag moves it. The pointer it has there needs the real one over it.
        var takes: [Int] = []
        for dx in -9...9 {
            let start = line()
            drag(window, from: grip(CGFloat(dx)), by: 30)
            if abs(line() - start - 30) < 1 { takes.append(dx) }
            click(window, grip(), times: 2)
        }
        expect("mouse, divider: it can be taken over at least 5 points", takes.count >= 5 && takes.contains(0) && takes.count < 19, "\(takes)")
    }

    /// The edges of the window, taken with the mouse. As clear as glass, in case AppKit moves it.
    private static func edges(_ old: NSWindow) {
        guard let window = PanelWindow.backlog.window else { return }
        window.alphaValue = 0
        defer { window.alphaValue = 1 }
        /// AppKit follows an edge in a loop of its own, so a timer moves the mouse. It lets go
        /// more than once: a loop that missed it would wait for ever.
        func pull(_ p: NSPoint, by d: CGVector) -> NSRect {
            let from = window.frame
            func at(_ part: CGFloat) -> NSPoint {
                window.convertPoint(fromScreen: NSPoint(x: from.minX + p.x + d.dx * part, y: from.minY + p.y + d.dy * part))
            }
            var step = 0
            // A hand is never still: a little the other way first.
            post(.leftMouseDown, window, at(0))
            post(.leftMouseDragged, window, at(-0.01))
            let hand = Timer(timeInterval: 0.03, repeats: true) { hand in
                MainActor.assumeIsolated {
                    step += 1
                    post(step <= 10 ? .leftMouseDragged : .leftMouseUp, window, at(CGFloat(min(step, 10)) / 10))
                    if step == 14 { hand.invalidate() }
                }
            }
            RunLoop.main.add(hand, forMode: .common)
            pump(0.8)
            return window.frame
        }
        let start = window.frame
        window.setFrame(NSRect(origin: start.origin, size: .zero), display: false)
        let least = window.frame.size
        let left = NSPoint(x: 1, y: 300), right = NSPoint(x: start.width - 1, y: 300)
        let bottom = NSPoint(x: 470, y: 1)
        // Out of sight AppKit does not take the right edge inward, of a plain window neither, nor the top one down.
        let pulls: [(String, NSPoint, CGVector, NSRect)] = [
            ("the right edge, outward", right, CGVector(dx: 100, dy: 0), NSRect(x: start.minX, y: start.minY, width: start.width + 100, height: start.height)),
            ("the left edge, outward", left, CGVector(dx: -100, dy: 0), NSRect(x: start.minX - 100, y: start.minY, width: start.width + 100, height: start.height)),
            ("the left edge, inward", left, CGVector(dx: 100, dy: 0), NSRect(x: start.minX + 100, y: start.minY, width: start.width - 100, height: start.height)),
            ("the left edge, past the minimum", left, CGVector(dx: 700, dy: 0), NSRect(x: start.maxX - least.width, y: start.minY, width: least.width, height: start.height)),
            ("the bottom edge, past the minimum", bottom, CGVector(dx: 0, dy: 500), NSRect(x: start.minX, y: start.maxY - least.height, width: start.width, height: least.height)),
        ]
        for (what, p, d, wanted) in pulls {
            window.setFrame(start, display: true)
            spin(0.2)
            let now = pull(p, by: d)
            expect("mouse, edges: \(what), and the others stay", now == wanted, "\(start) became \(now), wanted \(wanted)")
        }
        window.setFrame(start, display: true)
        spin(0.4)
        steps(window, least)
    }

    /// The two edges the mouse cannot take here, in the frames AppKit asks for
    /// while a hand drags them: the other three edges rest, past the minimum too.
    private static func steps(_ window: NSWindow, _ least: NSSize) {
        let start = window.frame
        for (what, height) in [("the right edge, inward", false), ("the top edge, down", true)] {
            window.setFrame(start, display: true)
            spin(0.2)
            var moved = 0, wrong: [String] = []
            for step in stride(from: CGFloat(0), through: 760, by: 20) {
                let asked = height ? NSRect(x: start.minX, y: start.minY, width: start.width, height: start.height - step)
                    : NSRect(x: start.minX, y: start.minY, width: start.width - step, height: start.height)
                guard asked.width > 0, asked.height > 0 else { break }
                window.setFrame(asked, display: true)
                let now = window.frame
                if now.minX != start.minX || now.minY != start.minY || (height ? now.maxX != start.maxX : now.maxY != start.maxY) { moved += 1 }
                if Int(step) % 100 == 0 { spin(0.2); wrong += faults(in: window).wrong.map { "\(now.size): \($0)" } }
            }
            let end = window.frame.size
            expect("edges: \(what), to the minimum", height ? end.height == least.height : end.width == least.width, "\(end), least \(least)")
            expect("edges: \(what), and the others stay", moved == 0, "\(moved) times")
            expect("edges: \(what), and nothing is cut off on the way", wrong.isEmpty, wrong.prefix(8).joined(separator: "\n      "))
        }
        window.setFrame(start, display: true)
        spin(0.4)
    }

    // MARK: - Full screen

    /// Full screen needs a display. What it does to the window is a new frame
    /// between two notices, and that can be done here.
    static func fullScreen() {
        guard let window = PanelWindow.backlog.window else { return expect("the backlog has a window", false) }
        let key = "marvin.backlog.windowFrame"
        func saved() -> String { UserDefaults.standard.string(forKey: key) ?? "nothing" }
        func note(_ name: Notification.Name) { NotificationCenter.default.post(name: name, object: window) }
        ask(window, NSSize(width: 940, height: 640))
        spin(0.6)
        for (width, height) in [(1470, 956), (1920, 1080), (3440, 1440)] {
            // Moved and at once put to full screen: the move counts.
            let place = window.frame.offsetBy(dx: 12, dy: -6)
            window.setFrame(place, display: true)
            note(NSWindow.willEnterFullScreenNotification)
            window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: height), display: true)
            note(NSWindow.didEnterFullScreenNotification)
            spin(0.6)
            expect("full screen \(width): the window fills it", window.frame.size == NSSize(width: width, height: height), "\(window.frame)")
            select(window)
            expect("full screen \(width): the list and the detail", named(window, "Edit") != nil && named(window, "Add") != nil && named(window, "Back to the list") == nil)
            let (seen, wrong) = faults(in: window)
            expect("full screen \(width): nothing is cut off or covered (\(seen) elements)", wrong.isEmpty && seen > 4, wrong.prefix(8).joined(separator: "\n      "))
            expect("full screen \(width): its size is not the one that is remembered", saved() == PanelFrame.encode(place), "\(saved()), wanted \(place)")
            shoot(window, "full-screen-\(width)")
            note(NSWindow.willExitFullScreenNotification)
            window.setFrame(place, display: true)
            note(NSWindow.didExitFullScreenNotification)
            spin(0.6)
            expect("full screen \(width): afterwards it is as before", window.frame == place && saved() == PanelFrame.encode(place), "\(window.frame), \(saved())")
            let (_, after) = faults(in: window)
            expect("full screen \(width): and nothing is cut off", after.isEmpty, after.prefix(8).joined(separator: "\n      "))
        }
        // Closed out of full screen, it opens at its own size again.
        let place = window.frame
        note(NSWindow.willEnterFullScreenNotification)
        window.setFrame(NSRect(x: -12_000, y: -12_000, width: 1920, height: 1080), display: true)
        note(NSWindow.didEnterFullScreenNotification)
        spin(0.4)
        PanelWindow.backlog.close()
        PanelRequests.openBacklog()
        spin(1.5)
        expect("full screen: closed in it, the window opens at its own size", PanelWindow.backlog.window?.frame == place, "\(PanelWindow.backlog.window?.frame ?? .zero), wanted \(place)")
    }
}
