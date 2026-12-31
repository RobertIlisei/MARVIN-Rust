// LiveCheckLibrary — updates of skills and plugins, from a new commit in a
// repository to the replaced folder, through the panes' own buttons (ADR-0154).
//
// Everything is made up here: the repositories lie in the check's folder, and
// so do the home folder whose `.claude` is written and the place a removed
// skill goes to. The buttons are pressed the way VoiceOver presses them.

import AppKit
import Foundation
import MARVINLogic
import SwiftUI

@MainActor
extension LiveCheck {
    func library() async {
        // In the check's folder, never the user's Trash.
        let trash = root.appendingPathComponent("trash", isDirectory: true)
        let before = LibraryUpdatesModel.trash
        LibraryUpdatesModel.trash = { folder in
            try FileManager.default.createDirectory(at: trash, withIntermediateDirectories: true)
            try FileManager.default.moveItem(at: folder, to: trash.appendingPathComponent(folder.lastPathComponent))
        }
        defer { LibraryUpdatesModel.trash = before }
        // SwiftUI builds its accessibility tree once something asks for it.
        NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
        await check("skills: a review of what waits installs what is ticked, and nothing else") { try await skillUpdates() }
        await check("skills: one whose source is gone is left in peace or goes to the Trash") { try await skillsWithoutSource() }
        await check("plugins: the same review, and one leaves the shared list") { try await pluginUpdates() }
    }

    // MARK: Repositories

    private func repository(_ name: String) -> String { root.appendingPathComponent("sources/\(name)").path }

    private func commit(_ name: String) throws {
        try git("add", "-A", in: repository(name))
        try git("commit", "-q", "-m", "made up", in: repository(name))
    }

    private func skill(_ name: String, _ text: String) throws {
        try write("sources/\(name)/skills/\(name)/SKILL.md", "---\nname: \(name)\ndescription: A made-up skill.\n---\n\n\(text)\n")
    }

    private func installed(_ name: String) -> String { read("home/.claude/skills/\(name)/SKILL.md") }

    /// As the panes ask for it: with the app's key.
    private func add(_ route: String, _ body: [String: Any]) async throws {
        var request = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/\(route)"))
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("1", forHTTPHeaderField: "x-marvin-client")
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await UserKey.send(request)
        try need((response as? HTTPURLResponse)?.statusCode == 200, "\(route): \(String(decoding: data.prefix(400), as: UTF8.self))")
    }

    // MARK: The panes

    /// A pane in a window that is on no screen, at its Updates.
    private func window(_ pane: some View, _ width: CGFloat) -> NSWindow {
        MarvinBridge.shared.applyProjectsLoad(projects: [BridgeProject(id: project, name: "Atlas", workDir: work)], activeId: project)
        let host = NSHostingView(rootView: pane.environment(HealthMonitor()).environment(MarvinBridge.shared))
        host.sizingOptions = []
        let window = CheckWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: 760), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = host
        window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: 760), display: true)
        window.orderFront(nil)
        return window
    }

    /// What can be pressed in the window, or in the sheet over it.
    private func elements(_ window: NSWindow) -> [SidebarSnapshot.Element] { SidebarSnapshot.elements(in: window.attachedSheet ?? window) }

    /// The same with every plain text.
    private func texts(_ window: NSWindow) -> [String] {
        SidebarSnapshot.elements(in: window.attachedSheet ?? window, withTexts: true).map(\.label)
    }

    private func press(_ label: String, _ window: NSWindow, last: Bool = false) async throws {
        var node: AnyObject?
        try await untilSeen("“\(label)”", window) {
            let all = self.elements(window).filter { $0.label.hasPrefix(label) && ($0.node.isAccessibilityEnabled?() ?? true) }
            node = (last ? all.last : all.first)?.node
            return node != nil
        }
        // A button that says yes to something takes no press in its first moment.
        try await Task.sleep(for: .seconds(1))
        // The question of an alert has AppKit's own buttons.
        if let button = node as? NSButton ?? (node as? NSCell)?.controlView as? NSButton { return button.performClick(nil) }
        try need(node?.accessibilityPerformPress?() == true, "“\(label)” does not take a press")
    }

    private func untilSeen(_ what: String, _ window: NSWindow, _ there: () -> Bool) async throws {
        let deadline = Date().addingTimeInterval(30)
        while !there() {
            try need(Date() < deadline, "never on screen: \(what). There is: \(texts(window).joined(separator: " | ").prefix(1800))")
            try await Task.sleep(for: .milliseconds(100))
        }
    }

    private func ticked(_ window: NSWindow) -> [String] { elements(window).filter { $0.isSwitch && $0.on }.map(\.label) }

    private func picture(_ window: NSWindow, _ name: String) {
        let shown = window.attachedSheet ?? window
        guard let view = shown.contentView?.superview, let image = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
        view.cacheDisplay(in: view.bounds, to: image)
        try? image.representation(using: .png, properties: [:])?.write(to: root.appendingPathComponent("library-\(name).png"))
    }

    // MARK: The checks

    private func skillUpdates() async throws {
        let model = LibraryUpdatesModel.shared
        for name in ["clean", "linked", "scripted", "mine", "gone-kept", "gone-removed"] {
            try FileManager.default.createDirectory(atPath: repository(name), withIntermediateDirectories: true)
            try git("init", "-q", "-b", "main", in: repository(name))
            try skill(name, "The first text.")
            try commit(name)
            try await add("skills/add", ["url": "file://\(repository(name))", "scope": "user-global", "only": [name]])
            try need(installed(name).contains("The first text."), "\(name) is not installed")
        }
        for name in ["clean", "scripted", "mine"] { try skill(name, "The second text.") }
        try skill("linked", "The second text, with https://docs.example/start in it.")
        try write("sources/scripted/skills/scripted/scripts/run.sh", "#!/bin/sh\necho made up\n")
        for name in ["clean", "linked", "scripted", "mine"] { try commit(name) }
        for name in ["gone-kept", "gone-removed"] {
            try git("rm", "-r", "-q", "skills", in: repository(name))
            try write("sources/\(name)/readme.md", "Nothing here.\n")
            try commit(name)
        }
        try write("home/.claude/skills/mine/SKILL.md", installed("mine") + "\nMy own line.\n")

        let window = window(SkillsPane(library: model, seedPlace: LibraryPlace(tab: .updates)), 900)
        defer { SurfaceSnapshot.discard(window) }
        try await press("Check", window)
        try await untilSeen("the four that wait", window) { model.state.waiting("skill") == 4 && model.isIdle }
        try need(["gone-kept", "gone-removed"].allSatisfy { model.row("skill:\($0)")?.state == .gone }, "\(model.state.items)")
        picture(window, "1-pane")

        try await press("Review 4", window)
        try await untilSeen("the sheet with a link in words", window) { self.texts(window).contains("1 new link: docs.example") }
        for words in ["1 new script", "Only its text changed", "You changed your copy."] {
            try need(texts(window).contains(words), "the sheet does not say “\(words)”: \(texts(window))")
        }
        let start = ticked(window)
        try need(start.contains { $0.contains("clean") } && start.contains { $0.contains("linked") }
                 && !start.contains { $0.contains("scripted") || $0.contains("Take the new one") }, "ticked at the start: \(start)")
        picture(window, "2-sheet")
        try await press("Show the difference of linked", window)
        try await untilSeen("the new line", window) { self.texts(window).contains { $0.contains("docs.example/start in it") } }
        picture(window, "3-difference")

        // The source moves on while the sheet is open: that version was not shown.
        try skill("clean", "The third text.")
        try commit("clean")
        try await press("Update 2", window)
        try await untilSeen("the end of the run", window) { self.texts(window).contains { $0.contains("Changed since you looked, so not installed: clean.") } }
        picture(window, "4-one-moved-on")
        try need(installed("linked").contains("docs.example/start"), "the ticked one with the link was not installed")
        try need(installed("clean").contains("The first text."), "a version that nobody saw was installed")
        try need(installed("scripted").contains("The first text.") && installed("mine").contains("My own line."), "something without a tick was installed")
        try need(!ticked(window).contains { $0.contains("clean") }, "the tick stayed for another version")

        // Now each of the rest is chosen by hand, the user's own copy too.
        for label in ["clean", "scripted", "Take the new one"] { try await press(label, window) }
        try await press("Update 3", window)
        try await untilSeen("the pane without the sheet", window) { window.attachedSheet == nil && model.state.waiting("skill") == 0 }
        try need(installed("clean").contains("The third text."), "clean: \(installed("clean"))")
        try need(FileManager.default.isExecutableFile(atPath: root.appendingPathComponent("home/.claude/skills/scripted/scripts/run.sh").path)
                 || !read("home/.claude/skills/scripted/scripts/run.sh").isEmpty, "the script did not come along")
        try need(installed("mine").contains("The second text.") && !installed("mine").contains("My own line."), "mine: \(installed("mine"))")
        let kept = try some(model.row("skill:mine")?.kept.first, "the copy of mine that was replaced")
        try await model.goBack("skill:mine", to: kept.id, replaceMine: true, project: work)
        try need(installed("mine").contains("My own line."), "Go Back does not bring the user's copy back")
        picture(window, "5-after")
    }

    private func skillsWithoutSource() async throws {
        let model = LibraryUpdatesModel.shared
        func open(_ name: String) -> NSWindow {
            let file = root.appendingPathComponent("home/.claude/skills/\(name)/SKILL.md").path
            return window(SkillsPane(library: model, seedPlace: LibraryPlace(tab: .updates, selection: file, detailOpen: true)), 900)
        }
        let keep = open("gone-kept")
        defer { SurfaceSnapshot.discard(keep) }
        try await untilSeen("what it means", keep) { self.texts(keep).contains { $0.contains("Your copy on this Mac keeps working") } }
        picture(keep, "6-gone")
        try await press("Stop Asking", keep)
        try await untilSeen("held", keep) { model.row("skill:gone-kept")?.state == .held }
        try await model.check(project: work)
        try need(model.row("skill:gone-kept")?.state == .held && installed("gone-kept").contains("The first text."), "\(String(describing: model.row("skill:gone-kept")))")

        let away = open("gone-removed")
        defer { SurfaceSnapshot.discard(away) }
        try await press("Remove", away)
        try await untilSeen("the question", away) { away.attachedSheet != nil }
        picture(away, "7-question")
        try need(installed("gone-removed").contains("The first text."), "it went before the yes")
        try await press("Move to Trash", away)
        try await untilSeen("the list without it", away) { model.row("skill:gone-removed") == nil }
        try need(read("trash/gone-removed/SKILL.md").contains("The first text."), "it is not in the Trash")
    }

    private func pluginUpdates() async throws {
        let model = LibraryUpdatesModel.shared
        func market(_ plugins: [String]) throws {
            let list = plugins.map { ["name": $0, "source": "./\($0)"] }
            let json = try JSONSerialization.data(withJSONObject: ["name": "stand", "owner": ["name": "Made up"], "plugins": list] as [String: Any])
            try write("sources/stand/.claude-plugin/marketplace.json", String(decoding: json, as: UTF8.self))
        }
        func plugin(_ name: String, _ version: String) throws {
            try write("sources/stand/\(name)/.claude-plugin/plugin.json", #"{"name":"\#(name)","version":"\#(version)"}"#)
            try write("sources/stand/\(name)/skills/\(name)/SKILL.md", "---\nname: \(name)\ndescription: A made-up skill.\n---\n\nText of \(version).\n")
        }
        try FileManager.default.createDirectory(atPath: repository("stand"), withIntermediateDirectories: true)
        try git("init", "-q", "-b", "main", in: repository("stand"))
        try market(["toolbox", "leaving"])
        for name in ["toolbox", "leaving"] { try plugin(name, "1.0.0") }
        try commit("stand")
        for name in ["toolbox", "leaving"] { try await add("plugins/install", ["url": "file://\(repository("stand"))", "plugin": name]) }
        try plugin("toolbox", "1.1.0")
        try write("sources/stand/toolbox/hooks/hooks.json", "{}\n")
        try market(["toolbox"])
        try git("rm", "-r", "-q", "leaving", in: repository("stand"))
        try commit("stand")

        let window = window(PluginsPane(library: model, seedPlace: LibraryPlace(tab: .updates)), 900)
        defer { SurfaceSnapshot.discard(window) }
        try await press("Check", window)
        try await untilSeen("the one that waits", window) { model.state.waiting("plugin") == 1 && model.isIdle }
        let row = try some(model.state.rows(of: "plugin").first { $0.name == "toolbox" }, "the plugin")
        let gone = try some(model.state.rows(of: "plugin").first { $0.name == "leaving" }, "the other plugin")
        try need(gone.state == .gone, "\(gone)")
        try await press("Review 1", window)
        try await untilSeen("what it brings", window) { self.texts(window).contains("New or changed hooks") }
        try need(ticked(window).isEmpty, "hooks are ticked by themselves: \(ticked(window))")
        picture(window, "8-plugin-sheet")
        try await press("toolbox", window)
        try await press("Update 1", window)
        try await untilSeen("the new version", window) { model.row(row.id)?.from.name == "1.1.0" && window.attachedSheet == nil }
        let list = { self.read("home/.claude/plugins/installed_plugins.json") }
        try need(list().contains("1.1.0"), "the shared list does not name it: \(list())")

        try await press("leaving", window)
        try await press("Remove", window)
        try await untilSeen("the question", window) { window.attachedSheet != nil }
        try await press("Remove", window, last: true)
        try await untilSeen("the list without it", window) { model.row(gone.id) == nil }
        try need(!list().contains("leaving") && list().contains("toolbox"), "\(list())")
        picture(window, "9-plugins-after")
    }
}
