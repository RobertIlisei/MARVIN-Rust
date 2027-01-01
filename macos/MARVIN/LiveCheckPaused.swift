// A tab that stopped at the limit of automatic turns, against a real engine: the
// row says so, two clicks on Continue start one turn, and that turn is the user's.

import AppKit
import MARVINLogic

extension LiveCheck {
    func paused() async {
        let registry = SessionRegistry.shared, wasOpen = registry.projectId != nil
        /// As the engine leaves it behind its last automatic turn.
        func stop(_ session: String, since: String) throws {
            let file = root.appendingPathComponent("data/sessions/\(project)/\(session).meta.json")
            guard var meta = try JSONSerialization.jsonObject(with: Data(contentsOf: file)) as? [String: Any] else { throw Wrong("no record of \(session)") }
            meta["attention"] = ["kind": "chain-cap", "reason": "refused", "since": since, "turnId": "made-up",
                                 "excerpt": "Not started: the background job \u{201C}made-up tests\u{201D}."]
            try JSONSerialization.data(withJSONObject: meta).write(to: file)
        }
        func posture(_ session: String) throws -> NSDictionary {
            let kept = try JSONSerialization.jsonObject(with: Data(read("data/sessions/\(project)/\(session).meta.json").utf8)) as? [String: Any]
            return try some(kept?["posture"] as? NSDictionary, "the posture of \(session)")
        }
        func words(_ session: String) async throws -> [String] {
            try some(try await ChatService.shared.fetchSession(projectId: project, sessionId: session), "the transcript").turns
                .compactMap { if case .turnUser(_, let message, let supervisor, let author) = $0, supervisor == nil, author == nil { return message } else { return nil } }
        }
        await check("a paused tab: the row says why, and two clicks are one turn of the user's") {
            let before = try await words("one"), had = try posture("one")
            try stop("one", since: "2026-12-30T20:00:00.000Z")
            registry.start(projectId: project)
            registry.openTab("one")
            registry.refreshStates()
            try await until("the paused row") { PausedTab(registry.entry("one")) != nil }
            try need(registry.rowState("one") == .needsYou(1), "\(registry.rowState("one"))")
            try need(PausedTab(registry.entry("one"))?.headline.hasPrefix("Paused after 8 automatic turns.") == true, "\(String(describing: registry.entry("one")?.attention))")
            async let first: Void = registry.continueStopped("one")
            async let second: Void = registry.continueStopped("one")
            _ = await (first, second)
            try need(registry.continueFailure("one") == nil && !registry.isContinuing("one"), registry.continueFailure("one") ?? "still busy")
            try await until("the end of the turn") { try await words("one").count == before.count + 1 && registry.entry("one")?.isLive == false }
            let after = try await words("one")
            try need(after.last?.hasPrefix("Go on with the open work of this tab.") == true, "\(after)")
            try need(after.last?.contains("made-up tests") == false, "the engine's words are given as the user's")
            let has = try posture("one")
            try need(has == had, "\(has), before \(had)")
            try await until("a row that waits for nobody") { registry.refreshStates(); return registry.entry("one")?.attention == nil }
        }
        await check("a paused tab: a Continue that comes too late says so, and starts nothing") {
            try stop("one", since: "2026-12-30T21:00:00.000Z")
            registry.refreshStates()
            try await until("the paused row") { PausedTab(registry.entry("one")) != nil }
            // Another window was quicker, and the tab has paused again since.
            try stop("one", since: "2026-12-30T22:00:00.000Z")
            let before = try await words("one")
            do {
                try await SessionMetaService.continueStopped(projectId: project, sessionId: "one", since: "2026-12-30T21:00:00.000Z")
                throw Wrong("the old pause was continued")
            } catch let error as SessionMetaService.Failure {
                try need(error.code == "not-paused" && ErrorText.plain(error) == "This tab is not paused any more.", "\(error)")
            }
            try need(try await words("one") == before, "a turn was started")
            try await SessionMetaService.dismissAttention(projectId: project, sessionId: "one")
        }
        if !wasOpen { registry.stop() }
    }
}
