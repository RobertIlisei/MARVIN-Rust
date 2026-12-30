// How fast what the engine sends is seen: by the service, by the chat's model
// and on the chat's rows. A tool that runs for minutes is followed by nothing,
// so what is held back until more comes is held back for minutes.

import AppKit
import MARVINLogic
import SwiftUI

extension LiveCheck {
    private static let limit = 0.5
    /// For a whole window of a debug build at the lowest priority. What is held back until more
    /// comes would be 5 s late, the time the tool runs.
    private static let limitInWindow = 2.0

    /// "run it slowly <n>": a text and a tool, each with an id of its own, then silence.
    static func paced(_ write: [String: Any]) -> [[String: Any]] {
        let emit: (String, [String: Any]) -> [String: Any] = { id, block in
            ["emit": ["type": "assistant", "parent_tool_use_id": NSNull(),
                      "message": ["id": id, "role": "assistant", "content": [block]] as [String: Any]] as [String: Any]]
        }
        return (1...9).map { n in
            ["name": "slow \(n)", "match": "run it slowly \(n)", "steps": [
                emit("text-\(n)--", ["type": "text", "text": "Running only the ledger's tests, so it stays quick."]),
                emit("tool-\(n)--", ["type": "tool_use", "id": "slow-\(n)", "name": "Bash", "input": ["command": "sleep 5"]]),
                ["mark": "running-\(n)"], ["sleep_ms": 5000], ["result": [String: Any]()]] as [[String: Any]]]
        } + [["name": "breaks", "match": "what breaks", "steps": [
            emit("graph---", ["type": "tool_use", "id": "g1", "name": "mcp__marvin-graph__graph_affected", "input": ["symbol": "UsageLedger", "depth": 1]]),
            ["emit": ["type": "user", "parent_tool_use_id": NSNull(), "message": ["role": "user", "content": [
                ["type": "tool_result", "tool_use_id": "g1", "content": "3 callers"]]] as [String: Any]] as [String: Any]],
            emit("answer--", ["type": "text", "text": "Changing `UsageLedger` reaches three places outside its own file:\n\n- `LedgerStore.load` \u{2014} `Sources/App/Services/LedgerStore.swift:7`\n- `DashboardModel` \u{2014} `Sources/App/Views/DashboardModel.swift:4`\n- `CsvExporter.export` \u{2014} `Sources/App/Services/CsvExporter.swift:2`\n\n`record` and `entries` carry most of it. Adding a property is safe; renaming `entries` touches the exporter and the store."]),
            ["result": [String: Any]()]] as [[String: Any]]], ["name": "asks", "match": "ask me at once", "steps": [["mark": "asking"], write, ["result": [String: Any]()]] as [[String: Any]]]]
    }

    /// How long ago the stand-in made this mark, right after or before what is measured.
    private func since(_ mark: String) throws -> TimeInterval {
        let made = try FileManager.default.attributesOfItem(atPath: root.appendingPathComponent("marks/\(mark)").path)[.modificationDate] as? Date
        return Date().timeIntervalSince(try some(made, mark))
    }

    private func seconds(_ time: TimeInterval) -> String { String(format: "%.3f s", time) }

    func pace() async {
        await check("a tool that runs long is heard of at once") {
            var heard: TimeInterval?
            let request = ChatRequest(message: "run it slowly 1", cwd: work, projectId: project, marvinSessionId: "pace", permissionStrategy: "auto", tree: "shared")
            for try await event in ChatService.shared.streamTurn(request: request) {
                if case .cliEvent(let data) = event, heard == nil, String(decoding: data, as: UTF8.self).contains("slow-1") { heard = (try? since("running-1")) ?? 0 }
            }
            let late = try some(heard, "the tool call")
            print("      the service: \(seconds(late))")
            try need(late < Self.limit, "\(late) s late")
        }
        await check("a permission card is there at once") {
            var late: TimeInterval?
            _ = try await turn("pace", "ask me at once", strategy: "gated", onCard: { card in
                late = try since("asking")
                try await ChatService.shared.respondToConfirm(turnId: card.turnId, toolUseId: card.toolUseId, decision: .deny, denyMessage: "No.")
            })
            print("      the service: \(seconds(late ?? -1))")
            try need(try some(late, "the card") < Self.limit, "\(late!) s late")
        }
        await check("a quit knows of a turn in a project that is not open, and of nothing once it is over") {
            try need(SessionRegistry.shared.projectId == nil, "a project is open, so its feed would answer")
            await ProjectsService.shared.reload()
            var running: RunningWork?, took: TimeInterval = 0
            let request = ChatRequest(message: "run it slowly 9", cwd: work, projectId: project, marvinSessionId: "quit", permissionStrategy: "auto", tree: "shared")
            for try await event in ChatService.shared.streamTurn(request: request) {
                guard case .cliEvent(let data) = event, running == nil, String(decoding: data, as: UTF8.self).contains("slow-9") else { continue }
                let asked = Date()
                running = QuitWork.now()
                took = Date().timeIntervalSince(asked)
            }
            print("      asked for \(seconds(took))")
            try need(running?.tabs.map(\.id) == ["quit"], "\(running?.tabs as Any)")
            try need(QuitWork.now().tabs.isEmpty, "\(QuitWork.now().tabs)")
        }
        await check("the chat stays still, and a tool and a permission card are in it at once") { try await inTheWindow() }
    }

    /// The main window with a short talk in it, at sizes where a scroll bar that takes room and
    /// the lines beside it once chased each other without an end (up to 1700 sizes a second).
    /// It lies far outside of every screen, and this app has no Dock icon.
    private func inTheWindow() async throws {
        try need(NSScroller.preferredScrollerStyle == .legacy, "the scroll bars float here, so this check would see nothing: start it with scripts/live-check.sh")
        let model = ChatPreviewModel.shared, bridge = MarvinBridge.shared, prefs = NativePrefs.shared
        for name in ["Services/LedgerStore", "Services/CsvExporter", "Views/DashboardModel"] {
            try write("work/Sources/App/\(name).swift", String(repeating: "// made up\n", count: 20))
        }
        bridge.applyProjectsLoad(projects: [BridgeProject(id: project, name: "Atlas", workDir: work)], activeId: project)
        let asBefore = (brain: prefs.panes.brain, permission: prefs.permissionStrategy, chat: UserDefaults.standard.object(forKey: "marvin.chatWidth"))
        var rows: [String: Date] = [:]
        var changes = 0
        LayoutOscillationProbe.watch = { label, _ in
            if rows[label] == nil { rows[label] = Date() }
            if label == "transcript-stack" { changes += 1 }
        }
        defer {
            LayoutOscillationProbe.watch = nil
            if prefs.panes.brain != asBefore.brain { prefs.togglePane("brain") }
            prefs.setPermissionStrategy(asBefore.permission)
            UserDefaults.standard.set(asBefore.chat, forKey: "marvin.chatWidth")
            for f in bridge.openFiles { bridge.closeFile(f) }
        }
        prefs.setPermissionStrategy("gated")
        var wrong: [String] = []
        for (n, chat, file, brain, width, height) in [
            (2, 620, false, false, 1600, 1000), (3, 520, true, false, 1500, 960), (4, 480, true, true, 1500, 960),
        ] as [(Int, Double, Bool, Bool, CGFloat, CGFloat)] {
            // The preferences outlive the run, and a tab's record in them wins over the engine's.
            let session = "pace-\(n)-\(root.lastPathComponent)"
            _ = try await turn(session, "what breaks", strategy: "gated")
            UserDefaults.standard.set(chat, forKey: "marvin.chatWidth")
            if prefs.panes.brain != brain { prefs.togglePane("brain") }
            if file { bridge.setSelectedFile(work + "/Sources/App/Views/DashboardModel.swift") }
            let health = HealthMonitor()
            await health.refreshNow()
            let host = NSHostingView(rootView: ContentView().environment(health).environment(bridge))
            host.sizingOptions = []
            let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
                                  styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.toolbar = NSToolbar(identifier: "pace")
            window.toolbarStyle = .unified
            window.contentView = host
            window.setFrame(NSRect(x: -12_000, y: -12_000, width: width, height: height), display: true)
            window.orderFront(nil)
            defer { SurfaceSnapshot.discard(window) }
            changes = 0
            model.hydrate(projectId: project, sessionId: session, tail: 50)
            try await until("the tab is read") { !model.isHydrating }

            var told: [String] = [], bad = false
            func still(_ when: String) async throws {
                try await Task.sleep(for: .seconds(0.8))
                // The loop is at its worst right here, and may end by itself: 253 sizes against 5 to 13.
                told.append("\(changes) sizes before")
                if changes > 40 { bad = true }
                changes = 0
                try await Task.sleep(for: .seconds(1))
                let bar = Self.transcript(in: host)
                let floats = bar?.scrollerStyle == .overlay && bar?.hasVerticalScroller == true
                told.append("\(changes) sizes a second \(when)\(floats ? "" : ", no floating bar")")
                if changes > 0 || !floats { bad = true }
            }
            func soon(_ what: String, _ late: TimeInterval) {
                told.append("\(what) after \(seconds(late))")
                if late > Self.limitInWindow { bad = true }
            }
            // Asked more often than `until` does, or the asking is what is measured.
            func wait(_ what: String, _ there: () -> Bool) async throws {
                let deadline = Date().addingTimeInterval(20)
                while !there() {
                    try need(Date() < deadline, "\(Int(width))x\(Int(height)), chat \(Int(chat)): \(told.joined(separator: "; ")); then never came: \(what)")
                    try await Task.sleep(for: .milliseconds(5))
                }
            }
            try await still("while nothing happens")
            let row = "transcript-row tool-\(n)-- assistant"
            model.draft = "run it slowly \(n)"
            model.send(cwd: work)
            try await wait("the tool in the chat") { model.messages.contains { $0.id == "tool-\(n)--" } }
            soon("the tool", try since("running-\(n)"))
            try await wait("the row of the tool") { rows[row] != nil }
            soon("its row", try since("running-\(n)") - Date().timeIntervalSince(rows[row]!))
            try await still("while it runs")
            try need(QuitWork.now().tabs.map(\.id) == [session], "a quit would stop \(QuitWork.now().tabs)")
            try await wait("the end of the turn") { !model.isSending }
            model.draft = "ask me at once"
            model.send(cwd: work)
            try await wait("the permission card") { !model.pendingConfirms.isEmpty }
            soon("the permission card", try since("asking"))
            model.respond(to: model.pendingConfirms[0], decision: .deny, denyMessage: "No.")
            try await wait("the end of the asking turn") { !model.isSending }
            let line = "\(Int(width))x\(Int(height)), chat \(Int(chat)): " + told.joined(separator: "; ")
            print("      " + line)
            if bad { wrong.append(line) }
        }
        try need(wrong.isEmpty, wrong.joined(separator: "\n"))
    }

    /// The scroll view of the chat's messages.
    private static func transcript(in view: NSView) -> NSScrollView? {
        if view is FloatingScrollBar.Anchor { return view.enclosingScrollView }
        for v in view.subviews { if let found = transcript(in: v) { return found } }
        return nil
    }
}
