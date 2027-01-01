// PanelWindowCheck — opens the Project Backlog and the Plans window outside of
// every screen, sets sizes on them as a person would, and reads back what is
// there: the smallest size that holds, and no control outside of the window or
// on top of another at any width.
//
//   scripts/panel-window-check.sh [folder for the pictures]
//
// Nothing here is reached without MARVIN_PANEL_CHECK. It refuses the ports and
// the home of an installed MARVIN; the stand-in sidecar answers with invented data.

import AppKit
import MARVINLogic
import SwiftUI

@MainActor enum PanelWindowCheck {
    private static var failures: [String] = []
    private static var count = 0
    private static var out = URL(fileURLWithPath: "/tmp")

    /// Runs the check and ends the app, before a window of the app exists.
    static func runIfRequested() {
        let env = ProcessInfo.processInfo.environment
        guard let folder = env["MARVIN_PANEL_CHECK"], !folder.isEmpty else { return }
        guard ![3030, 3130].contains(ServerConfig.port),
              FileManager.default.homeDirectoryForCurrentUser.path.hasPrefix(folder + "/") else {
            print("panel check: start it with scripts/panel-window-check.sh")
            exit(2)
        }
        if let complaint = BuiltForSDK.complaint { print("panel check: \(complaint)"); exit(2) }
        out = URL(fileURLWithPath: env["MARVIN_PANEL_OUT"] ?? folder, isDirectory: true)
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        NSApplication.shared.setActivationPolicy(.prohibited)
        PanelWindow.stage = screen
        CheckWindows.keepOffDisplays()
        SupervisorModel.shared.offline = true
        func stand() -> FixtureSidecar? { FixtureSidecar(port: ServerConfig.port) { method, path, query in
            if method != "GET" { sent.value += "\(method) \(path)\n" }
            return path == "/api/backlog/counts"
                ? .json(countsJSON.value)
                : SurfaceRoutes.handle(method: method, path: path, query: query)
        } }
        // The port was free a moment ago, and the system may not have let go of it yet.
        var sidecar = stand(), tries = 1
        while sidecar?.start() != true {
            guard tries < 5 else { print("panel check: port \(ServerConfig.port) is taken"); exit(2) }
            tries += 1
            Thread.sleep(forTimeInterval: 1)
            sidecar = stand()
        }
        SurfaceFixtures.populateBridge(MarvinBridge.shared)
        // SwiftUI builds its accessibility tree once something asks for it.
        NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
        // What the check sets goes to the preferences of this program's name, which
        // are not in the check's own home. It starts without them and puts them back.
        let settings = UserDefaults.standard, name = ProcessInfo.processInfo.processName
        let before = settings.persistentDomain(forName: name) ?? [:]
        settings.setPersistentDomain([:], forName: name)
        run()
        settings.setPersistentDomain(before, forName: name)
        settings.synchronize()
        sidecar?.stop()
        print(failures.isEmpty ? "panel check: \(count) checks passed" : "panel check: \(failures.count) of \(count) failed")
        exit(failures.isEmpty ? 0 : 1)
    }

    static func expect(_ what: String, _ ok: Bool, _ got: @autoclosure () -> String = "") {
        count += 1
        print(ok ? "ok    \(what)" : "FAIL  \(what)\n      \(got())")
        if !ok { failures.append(what) }
        fflush(stdout)
    }

    static func spin(_ seconds: TimeInterval) { RunLoop.main.run(until: Date().addingTimeInterval(seconds)) }

    // MARK: - What is in the window

    struct Element {
        let role: String
        let label: String
        let frame: NSRect
        let scrolls: Bool
        let node: AnyObject
    }

    private static let controls: Set<String> = [
        "AXButton", "AXRadioButton", "AXRadioGroup", "AXPopUpButton", "AXMenuButton", "AXTextField", "AXCheckBox", "AXSegmentedControl",
    ]

    /// The window's accessibility tree, the one VoiceOver reads.
    static func elements(in window: NSWindow) -> [Element] {
        var found: [Element] = []
        func text(_ e: AnyObject, _ name: String) -> String {
            guard e.responds(to: Selector(name)), let v = e.perform(Selector(name))?.takeUnretainedValue() else { return "" }
            return v as? String ?? (v as? NSAttributedString)?.string ?? ""
        }
        func walk(_ any: Any, _ depth: Int, _ scrolls: Bool) {
            guard depth < 60 else { return }
            let e = any as AnyObject
            let role = text(e, "accessibilityRole")
            let label = [text(e, "accessibilityLabel"), text(e, "accessibilityTitle"), text(e, "accessibilityValue")].first { !$0.isEmpty } ?? ""
            let frame = e.accessibilityFrame?() ?? .zero
            if frame.width > 1, frame.height > 1, !role.isEmpty {
                found.append(Element(role: role, label: label, frame: frame, scrolls: scrolls, node: e))
            }
            for child in (e.accessibilityChildren?() ?? nil) ?? [] { walk(child, depth + 1, scrolls || role == "AXScrollArea") }
        }
        if let content = window.contentView { walk(content, 0, false) }
        // A table answers VoiceOver with its rows only when it is on a screen.
        table(window)?.enumerateAvailableRowViews { row, _ in
            for cell in row.subviews { for part in cell.subviews { walk(part, 0, true) } }
        }
        return found
    }

    /// What sticks out of the window, or lies on another control.
    static func faults(in window: NSWindow) -> (seen: Int, wrong: [String]) {
        window.contentView?.layoutSubtreeIfNeeded()
        let area = window.convertToScreen(window.contentLayoutRect)
        let all = elements(in: window).filter { controls.contains($0.role) || ($0.role == "AXStaticText" && !$0.label.isEmpty) }
        var wrong: [String] = []
        for e in all {
            let left = area.minX - e.frame.minX, right = e.frame.maxX - area.maxX
            let below = area.minY - e.frame.minY, above = e.frame.maxY - area.maxY
            if max(left, right) > 0.5 || (!e.scrolls && max(below, above) > 0.5) {
                wrong.append("\(e.role) “\(e.label.prefix(30))” sticks out: left \(Int(left)), right \(Int(right)), below \(Int(below)), above \(Int(above))")
            }
        }
        let fixed = all.filter { !$0.scrolls && $0.role != "AXRadioGroup" && $0.role != "AXSegmentedControl" }
        for (i, a) in fixed.enumerated() {
            for b in fixed[(i + 1)...] where a.frame != b.frame {
                let on = a.frame.intersection(b.frame)
                // A label inside its own button is the button's.
                if on.width > 2, on.height > 2, !a.frame.insetBy(dx: -1, dy: -1).contains(b.frame), !b.frame.insetBy(dx: -1, dy: -1).contains(a.frame) {
                    wrong.append("“\(a.label.prefix(30))” and “\(b.label.prefix(30))” overlap by \(Int(on.width)) x \(Int(on.height))")
                }
            }
        }
        return (all.count, wrong)
    }

    /// A size a person asks for; the top left corner stays, as when the lower right one is dragged.
    static func ask(_ window: NSWindow, _ size: NSSize) {
        let f = window.frame
        window.setFrame(NSRect(x: f.minX, y: f.maxY - size.height, width: size.width, height: size.height), display: true)
        spin(0.35)
    }

    static func shoot(_ window: NSWindow, _ name: String) {
        window.displayIfNeeded()
        guard let view = window.contentView?.superview, let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
        view.cacheDisplay(in: view.bounds, to: rep)
        try? rep.representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent(name + ".png"))
    }

    // MARK: - The checks

    private static let widths: [CGFloat] = [200, 480, 520, 600, 660, 720, 800, 940, 1180, 1400]
    /// A screen nobody has, for the windows of the check.
    private static let screen = CGRect(x: -12_000, y: -12_000, width: 1720, height: 1080)

    private static func run() {
        // Stands in for the main window.
        let main = CheckWindow(contentRect: CGRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        main.isReleasedWhenClosed = false
        main.title = "Main"
        main.setFrame(CGRect(x: screen.minX + 200, y: screen.minY + 100, width: 1200, height: 800), display: false)
        main.orderFront(nil)
        BacklogPlansFixtures.backlogMode = .full
        BacklogLiveStore.shared.start(projectId: "prj_atlas")

        opening(main)
        sizes("backlog, list only", .backlog, BacklogWindowLayout.least)
        oneColumn()
        sideBySide()
        mouse()
        fullScreen()
        longWords()
        manyItems()
        keys()
        promotion(main)
        project()
        plans()
        empty()
    }

    private static func opening(_ main: NSWindow) {
        PanelRequests.openBacklog()
        spin(2)
        guard let window = PanelWindow.backlog.window else { return expect("the backlog opens a window", false) }
        expect("it is a window of its own, with the three buttons", window.isVisible && !window.isSheet && window.sheetParent == nil && window.isMovable
            && window.styleMask.isSuperset(of: [.titled, .closable, .miniaturizable, .resizable]) && !window.styleMask.contains(.docModalWindow))
        expect("it can fill the screen", window.collectionBehavior.contains(.fullScreenPrimary))
        expect("it has the project's name", window.title == "Project Backlog \u{2014} Atlas" && window.subtitle.isEmpty,
               "\(window.title) / \(window.subtitle)")
        expect("it opens centred on the main window", abs(window.frame.midX - main.frame.midX) <= 1 && abs(window.frame.midY - main.frame.midY) <= 1,
               "\(window.frame) over \(main.frame)")
        expect("it is not taken for the main window", !MainWindowFocus.isMainCandidate(window) && MainWindowFocus.isMainCandidate(main))

        let place = CGRect(x: screen.minX + 90, y: screen.minY + 70, width: 1010, height: 690)
        window.setFrame(place, display: true)
        let key = "marvin.backlog.windowFrame", held = UserDefaults.standard.string(forKey: key)
        for step in 1...20 { window.setFrame(place.offsetBy(dx: CGFloat(20 - step), dy: 0), display: true) }
        expect("a move writes nothing while it goes on", UserDefaults.standard.string(forKey: key) == held)
        spin(0.6)
        expect("at rest, its place is remembered", UserDefaults.standard.string(forKey: key) == PanelFrame.encode(place),
               UserDefaults.standard.string(forKey: key) ?? "nothing")
        PanelRequests.openBacklog()
        expect("asked again, it is the same window", PanelWindow.backlog.window === window)
        PanelWindow.backlog.close()
        spin(0.2)
        expect("closed, it is gone", PanelWindow.backlog.window == nil && !window.isVisible)
        PanelRequests.openBacklog()
        spin(1.5)
        expect("opened again, it has its size and place", PanelWindow.backlog.window?.frame == place, "\(PanelWindow.backlog.window?.frame ?? .zero)")
        PanelWindow.backlog.close()
        UserDefaults.standard.set("9000,9000,5000,400", forKey: "marvin.backlog.windowFrame")
        PanelRequests.openBacklog()
        spin(1.5)
        let back = PanelWindow.backlog.window?.frame ?? .zero
        expect("off the screen and too big, it is moved back", screen.contains(back), "\(back)")
    }

    /// The minimum, the resting edges, and the ten widths.
    private static func sizes(_ name: String, _ panel: PanelWindow, _ least: CGSize) {
        guard let window = panel.window else { return expect("\(name): there is a window", false) }
        let corner = CGPoint(x: window.frame.minX, y: window.frame.maxY)
        ask(window, NSSize(width: 200, height: 200))
        let size = window.contentLayoutRect.size
        expect("\(name): 200 x 200 stops at the minimum", size == least, "it is \(size), wanted \(least)")
        expect("\(name): and the top left corner stays", CGPoint(x: window.frame.minX, y: window.frame.maxY) == corner, "\(window.frame) from \(corner)")
        for height in [least.height, 640] {
            for width in widths {
                ask(window, NSSize(width: width, height: height + 32))
                let (seen, wrong) = faults(in: window)
                expect("\(name): nothing is cut off or covered at \(Int(width)) (\(Int(window.frame.width)) x \(Int(window.frame.height)), \(seen) elements)",
                       wrong.isEmpty && seen > 4, wrong.prefix(8).joined(separator: "\n      "))
            }
        }
    }

    static func named(_ window: NSWindow, _ label: String) -> Element? {
        elements(in: window).first { $0.label.hasPrefix(label) }
    }

    private static func press(_ window: NSWindow, _ label: String) {
        let e = elements(in: window).first { $0.label.hasPrefix(label) && $0.role != "AXStaticText" }
        expect("\u{201C}\(label)\u{201D} can be pressed", e?.node.accessibilityPerformPress?() == true, "found: \(e != nil)")
        spin(0.4)
    }

    static func key(_ window: NSWindow, _ characters: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) {
        let event = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime,
                                     windowNumber: window.windowNumber, context: nil, characters: characters,
                                     charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code)!
        if !flags.isEmpty, window.performKeyEquivalent(with: event) { spin(0.4); return }
        window.sendEvent(event)
        spin(0.4)
    }

    static func table(_ window: NSWindow) -> NSTableView? { view(window) }

    static func view<V: NSView>(_ window: NSWindow) -> V? {
        func find(_ v: NSView) -> V? { (v as? V) ?? v.subviews.lazy.compactMap(find).first }
        return window.contentView.flatMap(find)
    }

    /// Selects the first item under the first heading.
    static func select(_ window: NSWindow, row: Int = 1) {
        guard let table = table(window) else { return expect("there is a list", false) }
        window.makeFirstResponder(table)
        table.selectRowIndexes([row], byExtendingSelection: false)
        spin(0.5)
    }

    private static let detail = "Choose an item"

    private static func oneColumn() {
        guard let window = PanelWindow.backlog.window else { return }
        ask(window, NSSize(width: 480, height: 640))
        select(window)
        expect("one column: moving through the list stays in the list", named(window, "Back to the list") == nil && named(window, "Edit") == nil)
        key(window, "\u{F703}", 124, [.function, .numericPad])
        expect("one column: the right arrow shows the detail", named(window, "Back to the list") != nil && named(window, "Edit") != nil)
        expect("one column: and only the detail", named(window, "Add an item") == nil && named(window, "More actions for") == nil)
        sizes("backlog, detail open", .backlog, BacklogWindowLayout.least)
        ask(window, NSSize(width: 480, height: 640))
        expect("one column again: the detail is still there", named(window, "Back to the list") != nil)
        press(window, "Back to the list")
        expect("one column: Back shows the list", named(window, "Edit") == nil && named(window, "Add") != nil)
        expect("one column: with the item still selected", table(window)?.selectedRow == 1, "row \(table(window)?.selectedRow ?? -2)")
        let row = elements(in: window).lazy.compactMap { e in
            (e.node.accessibilityCustomActions?() ?? nil)?.first { $0.name == "Show details" }
        }.first
        expect("one column: VoiceOver has \u{201C}Show details\u{201D}", row?.handler?() == true)
        spin(0.4)
        expect("one column: and it shows them", named(window, "Edit") != nil)
        key(window, "[", 33, .command)
        expect("one column: Cmd-[ goes back", named(window, "Edit") == nil)
    }

    private static func sideBySide() {
        guard let window = PanelWindow.backlog.window else { return }
        ask(window, NSSize(width: 940, height: 640))
        select(window)
        expect("two columns: the list and the detail", named(window, "Edit") != nil && named(window, "Add") != nil && named(window, "Back to the list") == nil)
        func divider() -> CGFloat { (named(window, "Resize the list")?.frame.midX ?? 0) - window.frame.minX }
        let usual = divider()
        ask(window, NSSize(width: 1400, height: 640))
        expect("two columns: a wider window gives its room to the detail", usual > 300 && divider() == usual, "\(usual), then \(divider())")
        let line = named(window, "Resize the list")?.node
        _ = line?.accessibilityPerformIncrement?()
        spin(0.3)
        expect("two columns: the divider moves", divider() == usual + 24, "\(divider())")
        ask(window, NSSize(width: 660, height: 640))
        let tight = divider()
        ask(window, NSSize(width: 1400, height: 640))
        expect("two columns: it gives way in a narrow window and comes back", tight < usual && divider() == usual + 24, "\(tight), \(divider())")

        // The rows and their lines end where the list does, also where scroll bars take room.
        let edges = table(window).flatMap { table in table.enclosingScrollView.map { ($0.frame.width - table.frame.width, $0.scrollerStyle) } }
        expect("two columns: the rows reach the divider, under the scroll bar", edges?.0 == 0 && edges?.1 == .overlay, "\(String(describing: edges))")

        // A drag of the right edge, a step at a time.
        let left = window.frame.minX, top = window.frame.maxY
        var moved = 0, jumps = 0, last = divider()
        for width in stride(from: 1400, through: 480, by: -8) {
            window.setFrame(CGRect(x: left, y: top - 640, width: CGFloat(width), height: 640), display: true)
            if window.frame.minX != left || window.frame.maxY != top { moved += 1 }
        }
        for width in stride(from: 700, through: 1400, by: 20) {
            window.setFrame(CGRect(x: left, y: top - 640, width: CGFloat(width), height: 640), display: true)
            let now = divider()
            if width > 700, now < last - 0.5 { jumps += 1 }
            last = now
        }
        expect("dragging the right edge: the left one rests", moved == 0, "\(moved) times")
        expect("dragging the right edge: the divider never goes back and forth", jumps == 0, "\(jumps) times")
        window.contentView?.needsLayout = false
        spin(0.3)
        expect("dragging the right edge: then the layout is at rest", window.contentView?.needsLayout == false)
        sizes("backlog, with a selection", .backlog, BacklogWindowLayout.least)
    }

    /// How long the window takes for each step of a drag, with a list of 5,000 items.
    private static func manyItems() {
        PanelWindow.backlog.close()
        BacklogPlansFixtures.backlogSize = 4_990
        PanelRequests.openBacklog()
        spin(4)
        defer {
            PanelWindow.backlog.close()
            BacklogPlansFixtures.backlogSize = 294
            PanelRequests.openBacklog()
            spin(1.5)
        }
        guard let window = PanelWindow.backlog.window else { return expect("the backlog opens a window", false) }
        ask(window, NSSize(width: 1400, height: 640))
        select(window)
        let rows = table(window)?.numberOfRows ?? 0
        expect("a long list: thousands of rows (\(rows))", rows > 3_000)
        let left = window.frame.minX, top = window.frame.maxY
        // The list keeps its width while there is room, so the two halves differ.
        var steps: [Double] = [], wide: [Double] = []
        for pass in 0..<3 {
            for width in stride(from: 1400, through: 480, by: -8) {
                let began = ProcessInfo.processInfo.systemUptime
                window.setFrame(CGRect(x: left, y: top - 640, width: CGFloat(width), height: 640), display: true)
                CATransaction.flush()
                // The first pass makes what every later one has.
                let took = (ProcessInfo.processInfo.systemUptime - began) * 1000
                if pass > 0 { steps.append(took); if width >= 730 { wide.append(took) } }
            }
        }
        steps.sort()
        wide.sort()
        let middle = steps[steps.count / 2], slow = steps[steps.count * 95 / 100]
        let told = String(format: "half of the steps under %.1f ms, 95 of 100 under %.1f ms, the slowest %.1f ms; half under %.1f ms while the list keeps its width",
                          middle, slow, steps.last ?? 0, wide[wide.count / 2])
        expect("a long list: dragging the edge stays quick (\(told))", middle < 40)
    }

    /// Five-digit counts and three filters.
    private static func longWords() {
        guard let window = PanelWindow.backlog.window else { return }
        countsJSON.value = #"{"counts":{"open":23456,"provisional":12345,"doing":11111,"done":54321,"dismissed":34567,"blocked":0}}"#
        UserDefaults.standard.set("inProgress,blocked,notStarted", forKey: "marvin.backlog.statuses")
        UserDefaults.standard.set("chore,docs", forKey: "marvin.backlog.hiddenKinds")
        BacklogLiveStore.shared.refresh()
        spin(1)
        ask(window, NSSize(width: 1180, height: 640))
        expect("the counts have five digits", named(window, "Open 34567") != nil && named(window, "Resolved 88888") != nil,
               elements(in: window).map(\.label).filter { $0.contains("Open") || $0.contains("Resolved") }.joined(separator: " | "))
        sizes("backlog, five-digit counts and filters", .backlog, BacklogWindowLayout.least)
        BacklogPlansFixtures.backlogHasMore = true
        defer { BacklogPlansFixtures.backlogHasMore = false }
        let scopes: NSSegmentedControl? = view(window)
        scopes?.selectedSegment = 2
        scopes?.sendAction(scopes?.action, to: scopes?.target)
        spin(1.5)
        expect("the closed items and the way to more of them", named(window, "Load More") != nil)
        sizes("backlog, resolved with five digits", .backlog, BacklogWindowLayout.least)
        ask(window, NSSize(width: 480, height: 640))
        let menu = elements(in: window).first { $0.role == "AXPopUpButton" }
        let says = menu?.node.perform(Selector(("accessibilityValue")))?.takeUnretainedValue() as? String ?? ""
        let full = NSPopUpButton(frame: .zero, pullsDown: false)
        full.addItem(withTitle: "Resolved 88888")
        expect("the narrow menu says Resolved 88888 in full", says == "Resolved 88888" && (menu?.frame.width ?? 0) >= full.fittingSize.width - 1,
               "\(says), \(Int(menu?.frame.width ?? 0)) wide, needs \(Int(full.fittingSize.width))")
        shootAll("resolved", window, [480])
        UserDefaults.standard.removeObject(forKey: "marvin.backlog.statuses")
        UserDefaults.standard.removeObject(forKey: "marvin.backlog.hiddenKinds")
        PanelRequests.openBacklog(review: true)
        spin(1)
        expect("asked for the review, the open window goes there", named(window, "Keep") != nil)
        sizes("backlog, to review", .backlog, BacklogWindowLayout.least)
        shootAll("review", window, [480, 720])
        countsJSON.value = usualCounts
        BacklogLiveStore.shared.refresh()
        PanelWindow.backlog.close()
        PanelRequests.openBacklog()
        spin(1.5)
        if let window = PanelWindow.backlog.window {
            table(window)?.deselectAll(nil)
            spin(0.3)
            shootAll("list", window, pictures)
            select(window)
            for width in pictures {
                ask(window, NSSize(width: width, height: 640))
                if width < 641, named(window, "Back to the list") == nil { key(window, "\u{F703}", 124, [.function, .numericPad]) }
                shootBoth("selection-\(Int(width))", window)
            }
        }
    }

    private static func keys() {
        guard let window = PanelWindow.backlog.window else { return }
        ask(window, NSSize(width: 480, height: 640))
        if named(window, "Back to the list") == nil { select(window); key(window, "\u{F703}", 124, [.function, .numericPad]) }
        key(window, "f", 3, .command)
        spin(0.3)
        let field = (window.firstResponder as? NSTextView)?.delegate as? NSTextField
        expect("Cmd-F goes to the search field, from the detail too", field?.placeholderString == "Search backlog" || (field != nil && named(window, "Edit") == nil),
               "\(String(describing: window.firstResponder))")
        (window.firstResponder as? NSTextView)?.insertText("zzzq", replacementRange: NSRange(location: NSNotFound, length: 0))
        spin(0.5)
        expect("the search narrows the list", named(window, "No results") != nil)
        ask(window, NSSize(width: 1180, height: 640))
        ask(window, NSSize(width: 480, height: 640))
        expect("the text and the focus stay when the toolbar changes", (window.firstResponder as? NSTextView)?.string == "zzzq")
        key(window, "\u{1B}", 53)
        expect("Esc clears the search first", window.isVisible && named(window, "No results") == nil)
        key(window, "\u{1B}", 53)
        expect("then Esc closes the window", PanelWindow.backlog.window == nil)
        PanelRequests.openBacklog()
        spin(1)
        if let window = PanelWindow.backlog.window { key(window, "w", 13, .command) }
        expect("Cmd-W closes the window", PanelWindow.backlog.window == nil)

        final class Seen { var left = false }
        let seen = Seen()
        let probe = PanelWindow("probe", ideal: CGSize(width: 500, height: 300), least: CGSize(width: 480, height: 200)) {
            AnyView(Text("probe").onDisappear { seen.left = true })
        }
        probe.show()
        spin(0.4)
        probe.close()
        spin(0.4)
        expect("closing takes the content off, so a text in the making is saved", seen.left)
    }

    private static func promotion(_ main: NSWindow) {
        PanelRequests.openBacklog()
        spin(1.5)
        guard let window = PanelWindow.backlog.window else { return expect("the backlog opens a window", false) }
        SupervisorModel.shared.openWorkspace()
        press(window, "Promote to plan: ")
        let asked = PanelRequests.shared.promotion
        expect("Plan hands the item to the chat of its project", asked?.workDir == SurfaceFixtures.project, "\(String(describing: asked?.item.title))")
        expect("the chat is in view and the backlog stays open", !SupervisorModel.shared.workspaceOpen && window.isVisible && main.isVisible)
        let front = NSApp.orderedWindows
        expect("the main window comes forward", (front.firstIndex(of: main) ?? 99) < (front.firstIndex(of: window) ?? 0), "\(front.map(\.title))")
        PanelRequests.shared.promotion = nil
    }

    private static func project() {
        guard let window = PanelWindow.backlog.window else { return }
        let bridge = MarvinBridge.shared
        ask(window, NSSize(width: 940, height: 640))
        select(window)
        expect("an item is selected", named(window, "Edit") != nil)
        let two = [BridgeProject(id: "prj_atlas", name: "Atlas", workDir: SurfaceFixtures.project),
                   BridgeProject(id: "prj_harbor", name: "Harbor", workDir: "/tmp/demo/Harbor")]
        bridge.applyProjectsLoad(projects: two, activeId: "prj_harbor")
        spin(1.5)
        expect("another project: its name, and no selection", window.title.hasSuffix("Harbor") && named(window, "Edit") == nil && named(window, "Add") != nil, window.title)
        bridge.applyProjectsLoad(projects: two, activeId: nil)
        spin(0.6)
        expect("no project: the window says so", window.title == "Project Backlog" && named(window, "No project open") != nil, window.title)
        ask(window, NSSize(width: 200, height: 200))
        let (_, wrong) = faults(in: window)
        expect("no project: nothing is cut off at the minimum", wrong.isEmpty, wrong.joined(separator: "\n      "))
        bridge.applyProjectsLoad(projects: two, activeId: "prj_atlas")
        spin(1)
        PanelWindow.backlog.close()
    }

    private static func plans() {
        ChatPreviewModel.shared.plans = BacklogPlansFixtures.allPlans
        PanelWindow.plans.show()
        spin(1)
        guard let window = PanelWindow.plans.window else { return expect("the plans open a window", false) }
        expect("the plans have the project's name", window.title == "Plans \u{2014} Atlas", window.title)
        sizes("plans", .plans, CGSize(width: 480, height: 320))
        shootAll("plans", window, [480, 940])
        key(window, "\u{1B}", 53)
        expect("Esc closes the plans", PanelWindow.plans.window == nil)
    }

    private static func empty() {
        BacklogPlansFixtures.backlogMode = .empty
        countsJSON.value = #"{"counts":{"open":0,"provisional":0,"doing":0,"done":0,"dismissed":0,"blocked":0}}"#
        BacklogLiveStore.shared.refresh()
        PanelRequests.openBacklog()
        spin(1.5)
        guard let window = PanelWindow.backlog.window else { return expect("the backlog opens a window", false) }
        sizes("backlog, empty", .backlog, BacklogWindowLayout.least)
        shootAll("empty", window, pictures)
        PanelWindow.backlog.close()
    }

    // MARK: - Pictures

    private static let pictures: [CGFloat] = [480, 720, 940, 1400]

    private static func shootAll(_ name: String, _ window: NSWindow, _ widths: [CGFloat]) {
        for width in widths {
            ask(window, NSSize(width: width, height: 640))
            shootBoth("\(name)-\(Int(width))", window)
        }
    }

    private static func shootBoth(_ name: String, _ window: NSWindow) {
        for (look, appearance) in [("light", NSAppearance.Name.aqua), ("dark", .darkAqua)] {
            NSApp.appearance = NSAppearance(named: appearance)
            spin(0.4)
            shoot(window, "\(name)-\(look)")
        }
        NSApp.appearance = NSAppearance(named: .aqua)
    }

    nonisolated private static let usualCounts = #"{"counts":{"open":247,"provisional":14,"doing":5,"done":38,"dismissed":9,"blocked":0}}"#
    nonisolated private static let countsJSON = Box(usualCounts)

    /// What the window asked the engine to change, a line for each.
    nonisolated static let sent = Box("")

    /// Read by the stand-in's own queue.
    final class Box: @unchecked Sendable {
        private let lock = NSLock()
        private var text: String
        init(_ text: String) { self.text = text }
        var value: String {
            get { lock.withLock { text } }
            set { lock.withLock { text = newValue } }
        }
    }
}
