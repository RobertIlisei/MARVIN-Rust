// SurfaceSnapshotPausedTab: tabs that stopped at the limit of automatic turns
// (ADR-0130), in the Sessions pane and over the message box. Every name is made up.
//
//     MARVIN_PORT=39467 MARVIN_SNAPSHOT_VIEW=pane-sessions-paused MARVIN_SNAPSHOT_OUT=<dir> .build/debug/MARVIN
//
// Listed last in the harness: from here on the stand-in engine tells of these tabs.

import AppKit
import MARVINLogic
import SwiftUI

enum SurfacePausedTab {
    nonisolated(unsafe) static var active = false

    static let ids = (1...4).map { "a900000\($0)-0000-4000-8000-00000000000\($0)" }

    static func response(path: String) -> FixtureSidecar.Response? {
        guard active else { return nil }
        switch path {
        case "/api/sessions/watch": return .json(watchJSON())
        case "/api/chat/announce": return .stream()
        case "/api/sessions/continue":
            return .json(#"{"error":"This tab's worktree is gone.","code":"worktree-missing"}"#, status: 409)
        default: return nil
        }
    }

    private static func row(_ n: Int, _ title: String, minutes: Double, plan: String, attention: String) -> String {
        let at = SurfaceRoutesMore.iso(minutes)
        return #"{"marvinSessionId":"\#(ids[n])","state":"awaiting-you","title":"\#(title)","turn":null,"activity":null,"pending":[],"worktree":null,"tree":{"mode":"shared"},"lastTurn":{"turnId":"t-\#(n)","startedAt":"\#(SurfaceRoutesMore.iso(minutes + 4))","endedAt":"\#(at)","outcome":"completed","marker":null},"plan":\#(plan),"attention":{\#(attention),"since":"2026-12-30T20:0\#(n):00.000Z"},"updatedAt":"\#(at)"}"#
    }

    private static func watchJSON() -> String {
        let rows = [
            row(0, "Migrate the config loader", minutes: 95, plan: #"{"done":4,"total":7,"open":3}"#,
                attention: #""kind":"chain-cap","reason":"refused","excerpt":"Not started: the background job “full integration suite”.""#),
            row(1, "Fix the flaky cache test", minutes: 41, plan: #"{"done":5,"total":6,"open":1}"#,
                attention: #""kind":"chain-cap","reason":"limit","excerpt":"The last automatic turn ended with plan steps open.""#),
            row(2, "Draft the release notes", minutes: 12, plan: "null",
                attention: #""kind":"chain-cap","reason":"dropped","excerpt":"Given up because the tab stayed busy: “check the build again”.""#),
            row(3, "Pin the backoff range in a test", minutes: 6, plan: "null",
                attention: #""kind":"prose-question","excerpt":"Shall I pin it at 200 ms or read it from the config?""#),
        ]
        return #"{"projectId":"prj_atlas","generatedAt":"\#(SurfaceRoutesMore.iso(0))","rows":[\#(rows.joined(separator: ","))]}"#
    }

    /// `refused`: Continue was pressed in the first tab and the engine said no.
    @MainActor
    static func seed(refused: Bool = false) {
        UserDefaults.standard.set(ids, forKey: "marvin.chatTabs.prj_atlas")
        active = true
        SurfaceFixtures.populateBridge(MarvinBridge.shared)
        let registry = SessionRegistry.shared
        registry.stop()
        registry.start(projectId: "prj_atlas")
        wait { PausedTab(registry.entry(ids[2])) != nil }
        guard refused else { return }
        Task { await registry.continueStopped(ids[0]) }
        wait { registry.continueFailure(ids[0]) != nil }
    }

    @MainActor
    private static func wait(_ done: () -> Bool) {
        let deadline = Date().addingTimeInterval(5)
        while !done(), Date() < deadline { RunLoop.main.run(until: Date().addingTimeInterval(0.05)) }
    }

    @MainActor
    private static func chat(refused: Bool) {
        seed(refused: refused)
        let model = ChatPreviewModel.shared
        model.hydrate(projectId: "prj_atlas", sessionId: ids[0])
        RunLoop.main.run(until: Date().addingTimeInterval(0.6))
        model.lastError = nil
        model.messages = SurfaceFixtures.transcript
    }

    @MainActor
    static var surfaces: [SurfaceSnapshot.Surface] {
        typealias S = SurfaceSnapshot.Surface
        return [
            S("pane-sessions-paused", "Sessions: tabs that stopped by themselves, and one that asked a question", .populated,
              widths: [260, 420], height: 620, prepare: { seed() }) { AnyView(SessionsPane()) },
            S("pane-sessions-paused-refused", "Sessions: Continue did not work, and the row says why", .populated,
              widths: [260, 420], height: 680, prepare: { seed(refused: true) }) { AnyView(SessionsPane()) },
            S("chat-pane-paused", "Chat pane: the tab stopped at the limit of automatic turns", .populated,
              widths: [320, 520, 900], height: 720, prepare: { chat(refused: false) }) { AnyView(ChatPreviewView()) },
            S("chat-pane-paused-refused", "Chat pane: Continue did not work", .populated,
              widths: [320, 900], height: 720, prepare: { chat(refused: true) }) { AnyView(ChatPreviewView()) },
        ]
    }
}
