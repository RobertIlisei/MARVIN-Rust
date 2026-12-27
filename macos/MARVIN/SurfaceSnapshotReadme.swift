// SurfaceSnapshotReadme — the fixture behind the main-window picture in the
// README and the guides. Dev-only, and inert unless a `window-work-area` run
// also sets `MARVIN_SNAPSHOT_README=1`.
//
// One finished piece of work: two tabs on their own branches, the chat that
// produced the open file, a clean status bar. Everything is invented.

import Foundation
import MARVINLogic

enum ReadmeFixtures {
    static var active: Bool { ProcessInfo.processInfo.environment["MARVIN_SNAPSHOT_README"] == "1" }

    static let openFile = "Sources/App/Models/UsageLedger.swift"
    private static let tabs = [
        ("a1111111-0000-4000-8000-000000000001", "usage-summary", "Summarise usage by day"),
        ("d4444444-0000-4000-8000-000000000004", "fix-flaky-test", "Fix the flaky cache test"),
    ]

    /// The sidecar answers that differ for this picture; nil leaves the rest.
    static func response(path: String, root: String) -> FixtureSidecar.Response? {
        guard active else { return nil }
        let at = SurfaceRoutesMore.iso(2)
        switch path {
        case "/api/sessions":
            let rows = tabs.map { id, _, title in
                #"{"sessionId":"\#(id)","updatedAt":"\#(at)","bytes":4096,"firstUserMessage":"\#(title)","turnCount":2}"#
            }
            return .json(#"{"projectId":"prj_atlas","sessions":[\#(rows.joined(separator: ","))]}"#)
        case "/api/chat/announce":
            // No live turns: the shared fixture's feed would mark a tab working.
            return .stream()
        case "/api/sessions/watch":
            let rows = tabs.map { id, slug, title in
                #"{"marvinSessionId":"\#(id)","state":"idle","title":"\#(title)","turn":null,"activity":null,"pending":[],"worktree":\#(SurfaceRoutesMore.wt(slug, state: "session", commits: 1, dirty: false, behind: 0, closed: false)),"tree":\#(SurfaceRoutesMore.tree(slug)),"lastTurn":{"turnId":"t-\#(slug)","startedAt":"\#(SurfaceRoutesMore.iso(9))","endedAt":"\#(at)","outcome":"completed"},"cost":{"turns":2,"costUsd":0.21},"updatedAt":"\#(at)"}"#
            }
            let json = #"{"projectId":"prj_atlas","generatedAt":"\#(at)","rows":[\#(rows.joined(separator: ","))]}"#
            return .json(json.replacingOccurrences(of: "@ROOT@", with: root))
        default:
            return nil
        }
    }

    /// Before the window is built: the brain pane off (Metal does not draw
    /// offscreen), the two tabs open, a model named for each role.
    @MainActor static func prepare() {
        UserDefaults.standard.set(tabs.map(\.0), forKey: "marvin.chatTabs.prj_atlas")
        NativePrefs.shared.setLastSessionId(tabs[0].0, forProject: "prj_atlas")
        if NativePrefs.shared.panes.brain { NativePrefs.shared.togglePane("brain") }
        NativePrefs.shared.setModels(executor: "claude-opus-5", advisor: "claude-fable-5")
    }

    /// After the window has settled, when the stand-in has answered.
    @MainActor static func stage(_ bridge: MarvinBridge) {
        if bridge.panes.brain { NativePrefs.shared.togglePane("brain") }
        bridge.executorModel = "claude-opus-5"
        bridge.advisorModel = "claude-fable-5"
        bridge.permissionStrategy = "gated"
        ChatPreviewModel.shared.messages = transcript
        ChatPreviewModel.shared.lastError = nil
        bridge.setSelectedFile("\(SurfaceFixtures.project)/\(openFile)")
    }

    private static var transcript: [ChatMessage] {
        func message(_ id: String, _ role: ChatRole, _ blocks: [ChatBlock]) -> ChatMessage {
            ChatMessage(id: id, role: role, blocks: blocks, isStreaming: false,
                        createdAt: Date(timeIntervalSince1970: 1_700_000_000))
        }
        func tool(_ id: String, _ name: String, _ input: String, _ output: String) -> ChatBlock {
            .toolCall(id: id, name: name, input: SurfaceFixtures.json(input),
                      result: ChatToolResult(output: output, isError: false))
        }
        return [
            message("u1", .user, [.text(id: "u1t", text: "Add a busiest-day summary to the usage ledger, with a test.")]),
            message("a1", .assistant, [
                .text(id: "a1t", text: "I'll add `busiestDay` and `summary()` to `UsageLedger` and cover both with a test."),
                tool("t1", "Read", #"{"file_path":"Sources/App/Models/UsageLedger.swift"}"#, "struct UsageLedger {}"),
                tool("t2", "Edit", #"{"file_path":"Sources/App/Models/UsageLedger.swift","old_string":"}","new_string":"var busiestDay: String? }"}"#, "The file has been updated."),
                tool("t3", "Write", #"{"file_path":"Tests/AtlasTests/UsageLedgerTests.swift","content":"import XCTest"}"#, "File created."),
                tool("t4", "Bash", #"{"command":"swift test --filter UsageLedgerTests","description":"Run the ledger tests"}"#, "Executed 4 tests, with 0 failures"),
            ]),
            message("a2", .assistant, [.text(id: "a2t", text: """
            **Scope met:** the ledger reports its busiest day and lifetime cost, and 4 tests pass. Anything else, or should I stop?

            <!-- marvin:scope-met -->
            """)]),
        ]
    }
}
