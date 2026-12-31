// SurfaceSnapshotSidebar — dev-only checks of the REAL main window's sidebar.
// Inert unless `MARVIN_SNAPSHOT_VIEW=window-sidebar` and
// `MARVIN_SNAPSHOT_OUT=<dir>` are set; see SurfaceSnapshot.swift for the rules
// every snapshot run follows (a free `MARVIN_PORT`, never 3030). Unlike the
// other snapshots it decides: one PASS or FAIL line per check, exit code 1 when
// one failed.
//
//   width     The sidebar opens at the saved width, or at 260 pt without one,
//             and keeps the width the user dragged it to: a file opened from the
//             tree and closed, every pane, the panels, ⌘B, another project, the
//             window from 1600 to 1100 pt and back, and the next start.
//   library   A Skills or Plugins row switched with Space moves to the other
//             group, shows its new state there and leaves the selection when it
//             moves on.
//
// The window is never ordered front: the view tree lays out, takes key events and
// answers accessibility without that. Frames are read from the views, never
// through a `GeometryReader` (AGENTS.md).

import AppKit
import MARVINLogic
import SwiftUI

enum SidebarSnapshot {
    @MainActor private static var failures = 0
    @MainActor private static var out = URL(fileURLWithPath: "/")
    private static let splitKey = "NSSplitView Subview Frames marvin.main.v2"

    @MainActor
    static func run(out: URL) {
        self.out = out
        try? FileManager.default.createDirectory(at: out, withIntermediateDirectories: true)
        let library = LibraryState()
        let sidecar = FixtureSidecar(port: ServerConfig.port) { method, path, query in
            library.handle(path: path) ?? SurfaceRoutes.handle(method: method, path: path, query: query)
        }
        // An app bundle's preferences are a user's. The bare binary has its own.
        guard Bundle.main.bundleIdentifier == nil else {
            print("[sidebar] run the bare binary from .build, not an app bundle")
            exit(1)
        }
        guard sidecar?.start() == true else {
            print("[sidebar] could not bind the stand-in sidecar on \(ServerConfig.port); use a free MARVIN_PORT")
            exit(1)
        }
        let bridge = MarvinBridge.shared
        NativePrefs.shared.setPanes(MarvinBridge.PaneState())
        UpdateService.shared.stop()

        // SwiftUI builds its accessibility tree once something asks for it.
        NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))

        // The app's own window behind the harness saves its divider under the same name.
        for w in NSApp.windows where w.contentView != nil { SurfaceSnapshot.discard(w) }
        settle(0.3)
        UserDefaults.standard.removeObject(forKey: splitKey)
        latePane()
        starts(bridge)
        let window = width(bridge)
        libraryMoves(window, library)
        SurfaceSnapshot.discard(window)
        UserDefaults.standard.removeObject(forKey: splitKey)
        sidecar?.stop()
        print("[sidebar] \(failures == 0 ? "all checks passed" : "\(failures) checks FAILED"); pictures in \(out.path)")
        exit(failures == 0 ? 0 : 1)
    }

    // MARK: - The width

    /// SwiftUI may make a pane's views before they are in the split view. The
    /// divider was then neither restored nor saved for the whole run.
    @MainActor
    private static func latePane() {
        let key = "NSSplitView Subview Frames snapshot.late"
        UserDefaults.standard.set([
            "0.000000, 0.000000, 322.000000, 600.000000, NO, NO",
            "323.000000, 0.000000, 677.000000, 600.000000, NO, NO",
        ], forKey: key)
        let pane = NSHostingView(rootView: Color.clear.background(SplitViewAutosave(name: "snapshot.late")))
        pane.sizingOptions = []
        pane.frame = NSRect(x: 0, y: 0, width: 100, height: 600)
        pane.layoutSubtreeIfNeeded()
        settle(0.2)
        let split = NSSplitView(frame: NSRect(x: 0, y: 0, width: 1000, height: 600))
        split.isVertical = true
        split.dividerStyle = .thin
        split.addArrangedSubview(pane)
        split.addArrangedSubview(NSView(frame: NSRect(x: 101, y: 0, width: 899, height: 600)))
        let window = KeyWindow(contentRect: split.frame, styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = split
        settle(0.3)
        expect("a pane made before its split view gets the saved width", pane.frame.width == 322,
               "\(pane.frame.width) pt, saved as \(split.autosaveName ?? "nothing")")
        window.close()
        UserDefaults.standard.removeObject(forKey: key)
    }

    /// The app started with what an earlier run saved, light and dark by turns.
    @MainActor
    private static func starts(_ bridge: MarvinBridge) {
        // Saved, wanted. 100 to 126 is what earlier versions left behind by
        // themselves; it is put right once. Any other width is the user's.
        let cases: [(CGFloat?, CGFloat)] = [(nil, 260), (260, 260), (322, 322), (45, 45), (80, 80), (100, 260), (114, 260)]
        for (saved, wanted) in cases {
            for look in [NSAppearance.Name.aqua, .darkAqua] {
                UserDefaults.standard.removeObject(forKey: SplitViewAutosave.repairedKey)
                save(saved)
                NSApp.appearance = NSAppearance(named: look)
                var window = open(bridge, width: 1100, height: 800)
                let what = "\(saved.map { "\(Int($0)) pt saved" } ?? "nothing saved"), \(look == .aqua ? "light" : "dark")"
                check(what, window, wanted)
                resize(window, 1600, 950)
                check(what + ", then a 1600 pt window", window, wanted)
                close(window)
                window = open(bridge, width: 1600, height: 950)
                check(what + ", then started again", window, wanted)
                drag(window, to: 114)
                close(window)
                window = open(bridge, width: 1600, height: 950)
                check(what + ", then dragged to 114 pt and started again", window, 114)
                close(window)
            }
        }
        NSApp.appearance = NSAppearance(named: .aqua)
        UserDefaults.standard.removeObject(forKey: splitKey)
    }

    @MainActor
    private static func save(_ width: CGFloat?) {
        guard let width else { return UserDefaults.standard.removeObject(forKey: splitKey) }
        UserDefaults.standard.set([
            "0.000000, 0.000000, \(Double(width)), 778.000000, NO, NO",
            "\(Double(width + 1)), 0.000000, \(Double(1099 - width)), 778.000000, NO, NO",
        ], forKey: splitKey)
    }

    @MainActor
    private static func width(_ bridge: MarvinBridge) -> NSWindow {
        var window = open(bridge, width: 1600, height: 950)

        drag(window, to: 300)
        check("dragged to 300", window, 300)
        let file = "\(SurfaceFixtures.project)/Package.swift"
        for cycle in 1...3 {
            press(window, "Package.swift")
            settle(0.8)
            check("file opened, cycle \(cycle)", window, 300)
            let editor = find(MarvinEditorTextView.self, in: window.contentView) { _ in true }
            expect("the editor shows, cycle \(cycle)", bridge.selectedFilePath == file && (editor?.visibleRect.width ?? 0) > 300,
                   "selected=\(bridge.selectedFilePath ?? "nil") editor=\(editor.map { "\($0.visibleRect)" } ?? "none")")
            if cycle == 1 { picture(window, "file-open") }
            bridge.closeFile(file)
            settle(0.6)
            check("file closed, cycle \(cycle)", window, 300)
        }
        for tab in ["search", "sourceControl", "sessions", "skills", "plugins", "practice", "files"] {
            bridge.requestedLeftTab = tab
            settle(0.5)
            check("pane \(tab)", window, 300)
        }
        for pane in ["terminal", "preview", "brain"] {
            NativePrefs.shared.togglePane(pane)
            settle(0.6)
            check("\(pane) toggled", window, 300)
            NativePrefs.shared.togglePane(pane)
            settle(0.6)
            check("\(pane) toggled back", window, 300)
        }
        resize(window, 1100, 800)
        check("window 1100 pt", window, 300)
        resize(window, 1600, 950)
        check("window 1600 pt again", window, 300)
        bridge.setSelectedFile(file)
        settle(0.8)
        resize(window, 1100, 800)
        check("window 1100 pt, file open", window, 300)
        resize(window, 1600, 950)
        check("window 1600 pt again, file open", window, 300)
        bridge.closeFile(file)
        settle(0.6)
        for (id, name) in [("prj_harbor", "Harbor"), ("prj_atlas", "Atlas")] {
            bridge.applyProjectsLoad(projects: bridge.projects, activeId: id)
            settle(0.8)
            check("project changed to \(name)", window, 300)
        }
        close(window)

        window = open(bridge, width: 1600, height: 950)
        check("second launch", window, 300)
        NativePrefs.shared.togglePane("files")
        settle(0.6)
        expect("sidebar hidden", split(in: window)?.arrangedSubviews.count == 1, "")
        NativePrefs.shared.togglePane("files")
        settle(0.8)
        check("sidebar shown again", window, 300)
        return window
    }

    // MARK: - A row that moves

    @MainActor
    private static func libraryMoves(_ window: NSWindow, _ library: LibraryState) {
        drag(window, to: 260)
        // docs-writer is the first plugin that is on, so nothing is above it.
        for (pane, name, away) in [("skills", "canvas-poster", Arrow.up), ("plugins", "docs-writer", .down)] {
            press(window, pane.capitalized)
            spin(until: { switches(window)[name] != nil }, timeout: 4)
            settle(0.5)
            expect("\(name) starts off", switches(window)[name] == false, "\(switches(window))")
            press(window, name)
            settle(0.5)
            key(window, "\u{1B}", 53)
            settle(0.5)
            for round in 1...2 {
                library.turn(name, on: true)
                key(window, " ", 49)
                settle(1)
                expect("\(pane) \(round): \(name) shows on after Space", switches(window)[name] == true, "\(switches(window))")
                expect("\(pane) \(round): only \(name) is selected", selected(window) == [name], "\(selected(window))")
                arrow(window, away)
                settle(0.5)
                let next = selected(window)
                expect("\(pane) \(round): one other row is selected after \(away)", next.count == 1 && next != [name], "\(next)")
                if round == 1 { picture(window, "\(pane)-on-next-row") }
                arrow(window, away == .up ? .down : .up)
                settle(0.5)
                expect("\(pane) \(round): \(name) is selected after going back", selected(window) == [name], "\(selected(window))")
                library.turn(name, on: false)
                key(window, " ", 49)
                settle(1)
                expect("\(pane) \(round): \(name) shows off after Space", switches(window)[name] == false, "\(switches(window))")
                expect("\(pane) \(round): only \(name) is selected, off", selected(window) == [name], "\(selected(window))")
            }
        }
        SurfaceSnapshot.discard(window)
    }

    /// The fixture's skills and plugins, with the switches the checks turned.
    private final class LibraryState: @unchecked Sendable {
        private let lock = NSLock()
        private var on: [String: Bool] = [:]

        /// What the next save will have written: the stand-in does not read bodies.
        func turn(_ name: String, on: Bool) { lock.withLock { self.on[name] = on } }

        func handle(path: String) -> FixtureSidecar.Response? {
            let on = lock.withLock { self.on }
            func answer(_ json: String, _ change: (inout [String: Any]) -> Void) -> FixtureSidecar.Response? {
                let text = json.replacingOccurrences(of: "@ROOT@", with: SurfaceFixtures.project)
                guard var object = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [String: Any] else { return nil }
                change(&object)
                return (try? JSONSerialization.data(withJSONObject: object)).map { FixtureSidecar.Response(body: $0) }
            }
            switch path {
            case "/api/skills/enable":
                return .json(#"{"ok":true}"#)
            case "/api/skills":
                return answer(SurfaceRoutesMore.skills) { o in
                    guard var e = o["enablement"] as? [String: Any], let active = e["active"] as? [String] else { return }
                    e["active"] = active.filter { on[$0] != false } + on.filter(\.value).keys.filter { !active.contains($0) }
                    o["enablement"] = e
                }
            case "/api/plugins":
                return answer(SurfaceRoutesMore.plugins) { o in
                    o["plugins"] = (o["plugins"] as? [[String: Any]])?.map { p in
                        var p = p
                        if let name = p["name"] as? String, let want = on[name] { p["enabled"] = want }
                        return p
                    }
                }
            default: return nil
            }
        }
    }

    // MARK: - The window

    /// Takes keys and focus as the key window does, without being on a screen.
    private final class KeyWindow: CheckWindow {
        override var isKeyWindow: Bool { true }
        override var isMainWindow: Bool { true }
        override var canBecomeKey: Bool { true }
    }

    /// Starts as the app does: the window first, then the engine's answer, then
    /// the project, whose split appears in a window that is already laid out.
    @MainActor
    private static func open(_ bridge: MarvinBridge, width: CGFloat, height: CGFloat) -> NSWindow {
        bridge.applyProjectsLoad(projects: [], activeId: nil)
        let health = HealthMonitor()
        let host = NSHostingView(rootView: ContentView().environment(health).environment(bridge))
        host.sizingOptions = []
        let window = KeyWindow(
            contentRect: NSRect(x: 0, y: 0, width: width, height: height),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.toolbar = NSToolbar(identifier: "snapshot.sidebar")
        window.toolbarStyle = .unified
        window.contentView = host
        window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: height), display: true)
        Task { await health.refreshNow() }
        spin(until: { health.state.isOnline }, timeout: 6)
        settle(0.2)
        SurfaceFixtures.populateBridge(bridge)
        for f in bridge.openFiles { bridge.closeFile(f) }
        settle(1.2)
        return window
    }

    @MainActor
    private static func close(_ window: NSWindow) {
        SurfaceSnapshot.discard(window)
        settle(0.3)
    }

    @MainActor
    private static func resize(_ window: NSWindow, _ width: CGFloat, _ height: CGFloat) {
        // In steps, as a dragged corner does it.
        let from = window.frame.size
        for i in 1...8 {
            let t = CGFloat(i) / 8
            window.setFrame(NSRect(x: -12_000, y: -12_000, width: from.width + (width - from.width) * t,
                                   height: from.height + (height - from.height) * t), display: true)
            settle(0.03)
        }
        settle(0.6)
    }

    // MARK: - Input

    /// Puts the divider where a drag would. Mouse events do nothing in a
    /// window that is on no screen.
    @MainActor
    private static func drag(_ window: NSWindow, to width: CGFloat) {
        split(in: window)?.setPosition(width, ofDividerAt: 0)
        settle(0.6)
    }

    /// Presses a row the way VoiceOver does, which runs the row's tap action.
    /// SwiftUI ignores mouse events in a window that is on no screen.
    @MainActor
    private static func press(_ window: NSWindow, _ name: String) {
        let row = elements(in: window).first { $0.label.hasPrefix(name) && !$0.isSwitch }
        expect("\(name) can be pressed", row?.node.accessibilityPerformPress?() == true, "found: \(row != nil)")
    }

    @MainActor
    private static func key(_ window: NSWindow, _ characters: String, _ code: UInt16) {
        for type in [NSEvent.EventType.keyDown, .keyUp] {
            window.sendEvent(NSEvent.keyEvent(
                with: type, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                windowNumber: window.windowNumber, context: nil, characters: characters,
                charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code)!)
        }
    }

    private enum Arrow { case up, down }

    @MainActor
    private static func arrow(_ window: NSWindow, _ a: Arrow) {
        a == .up ? key(window, "\u{F700}", 126) : key(window, "\u{F701}", 125)
    }

    // MARK: - Reading

    struct Element {
        let node: AnyObject
        let label: String
        let frame: NSRect
        let selected: Bool
        let isSwitch: Bool
        let on: Bool
    }

    /// The window's accessibility tree, the one VoiceOver reads.
    @MainActor
    static func elements(in window: NSWindow, withTexts: Bool = false) -> [Element] {
        var found: [Element] = []
        func walk(_ any: Any, _ depth: Int) {
            guard depth < 60 else { return }
            // SwiftUI's nodes answer the accessibility selectors without
            // conforming to `NSAccessibilityProtocol`.
            let e = any as AnyObject
            let role = e.accessibilityRole?() ?? nil
            var label = [text(e, "accessibilityLabel"), text(e, "accessibilityTitle")].first { !$0.isEmpty } ?? ""
            // A plain text says what it shows in its value.
            if withTexts, label.isEmpty, role == .staticText { label = text(e, "accessibilityValue") }
            if !label.isEmpty {
                found.append(Element(node: e, label: label, frame: e.accessibilityFrame?() ?? .zero, selected: e.isAccessibilitySelected?() ?? false,
                                     isSwitch: role == .checkBox, on: "\((e.accessibilityValue?() ?? nil) ?? 0)" == "1"))
            }
            for child in (e.accessibilityChildren?() ?? nil) ?? [] { walk(child, depth + 1) }
        }
        if let content = window.contentView { walk(content, 0) }
        return found
    }

    /// SwiftUI answers with an attributed string where a string is declared.
    @MainActor
    private static func text(_ e: AnyObject, _ name: String) -> String {
        guard e.responds(to: Selector(name)), let v = e.perform(Selector(name))?.takeUnretainedValue() else { return "" }
        return v as? String ?? (v as? NSAttributedString)?.string ?? ""
    }

    /// Row name to what its switch shows.
    @MainActor
    private static func switches(_ window: NSWindow) -> [String: Bool] {
        let suffix = ", on in this project"
        return elements(in: window).filter { $0.isSwitch && $0.label.hasSuffix(suffix) }
            .reduce(into: [:]) { $0[String($1.label.dropLast(suffix.count))] = $1.on }
    }

    /// The names of the library rows drawn as selected.
    @MainActor
    private static func selected(_ window: NSWindow) -> [String] {
        let sidebar = split(in: window)?.arrangedSubviews.first.map { window.convertToScreen($0.convert($0.bounds, to: nil)) } ?? .zero
        return elements(in: window)
            .filter { $0.selected && !$0.isSwitch && $0.frame.width > 60 && sidebar.contains($0.frame) }
            .map { $0.label.split(separator: ".").first.map(String.init) ?? $0.label }
    }

    @MainActor
    private static func find<V: NSView>(_ type: V.Type, in root: NSView?, where ok: (V) -> Bool) -> V? {
        guard let root else { return nil }
        if let v = root as? V, ok(v) { return v }
        for s in root.subviews { if let v = find(type, in: s, where: ok) { return v } }
        return nil
    }

    @MainActor
    private static func split(in window: NSWindow) -> NSSplitView? {
        find(NSSplitView.self, in: window.contentView) { $0.isVertical }
    }

    // MARK: - Verdicts

    @MainActor
    private static func check(_ what: String, _ window: NSWindow, _ wanted: CGFloat) {
        window.contentView?.layoutSubtreeIfNeeded()
        let widths = split(in: window)?.arrangedSubviews.map(\.frame.width) ?? []
        expect("\(what): sidebar \(Int(wanted)) pt", widths.count == 2 && abs(widths[0] - wanted) <= 2, "columns \(widths)")
    }

    @MainActor
    private static func expect(_ what: String, _ ok: Bool, _ detail: String) {
        if !ok { failures += 1 }
        print("[sidebar] \(ok ? "PASS" : "FAIL") \(what)\(ok ? "" : " — \(detail)")")
    }

    @MainActor
    private static func picture(_ window: NSWindow, _ name: String) {
        guard let view = window.contentView?.superview, let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
        view.cacheDisplay(in: view.bounds, to: rep)
        try? rep.representation(using: .png, properties: [:])?.write(to: out.appendingPathComponent("\(name).png"))
    }

    @MainActor private static func settle(_ seconds: TimeInterval) {
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
    }

    @MainActor private static func spin(until done: () -> Bool, timeout: TimeInterval) {
        let deadline = Date().addingTimeInterval(timeout)
        while !done(), Date() < deadline { settle(0.05) }
    }
}
