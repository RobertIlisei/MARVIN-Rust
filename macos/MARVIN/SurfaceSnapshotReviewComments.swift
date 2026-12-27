// SurfaceSnapshotReviewComments — the Review Changes window with line comments
// on it, and the send sheet (see SurfaceSnapshot.swift for the rules every run
// follows). Comments are seeded in memory only, never written to UserDefaults.

import AppKit
import MARVINLogic
import SwiftUI

enum ReviewCommentFixtures {
    private static let sessionId = "fixture-comments"

    @MainActor
    private static func seed() {
        guard let diff = try? JSONDecoder().decode(
            AgentFileDiff.self, from: Data(SurfaceRoutes.changeDiffModified.utf8)) else { return }
        let hunks = ReviewChangesModel.number(diff)
        var list = LineCommentList()
        func add(_ hunk: Int, _ from: Int, _ to: Int, _ text: String, in hunks: [[UnifiedDiffLine]]) -> LineComment? {
            guard let anchor = LineCommentAnchor.make(
                path: diff.path, hunks: hunks,
                from: DiffLinePosition(hunk: hunk, line: from), to: DiffLinePosition(hunk: hunk, line: to))
            else { return nil }
            return list.add(anchor, text: text)
        }
        if let sent = add(0, 1, 1, "Keep `id` as a `UUID`.", in: hunks) { list.markSent([sent.id], at: Date()) }
        _ = add(0, 3, 3, "Why drop the `Double`? Callers still format it.", in: hunks)
        _ = add(1, 4, 6, "Sum in cents instead, then convert once. This wraps over several lines so the card has to grow.", in: hunks)
        // Written against a version of line 4 the diff no longer has.
        let older = [hunks[0].map { line in
            UnifiedDiff.number(header: "@@ -\(line.oldNumber ?? 1) +\(line.newNumber ?? 1) @@",
                               lines: [("added", "        let cost: Float")])[0]
        }]
        _ = add(0, 4, 4, "Float loses cents.", in: older)
        list.reconcile(path: diff.path, hunks: hunks)
        LineCommentStore.shared.seed(list, sessionId: sessionId)
    }

    @MainActor
    private static func screen(_ mode: DiffViewMode) -> AnyView {
        let model = ReviewChangesModel(cwd: SurfaceFixtures.project, marvinSessionId: sessionId)
        model.viewMode = mode
        return AnyView(ReviewChangesScreen(model: model))
    }

    /// ⇧⌘M, the keyboard way into the composer.
    private static let openComposer: @MainActor (NSView) -> Void = { host in
        guard let window = host.window, let event = NSEvent.keyEvent(
            with: .keyDown, location: .zero, modifierFlags: [.command, .shift], timestamp: 0,
            windowNumber: window.windowNumber, context: nil, characters: "M",
            charactersIgnoringModifiers: "m", isARepeat: false, keyCode: 46),
            window.performKeyEquivalent(with: event)
        else {
            FileHandle.standardError.write(Data("surface snapshot: ⇧⌘M did nothing\n".utf8))
            return
        }
        RunLoop.main.run(until: Date().addingTimeInterval(0.8))
    }

    @MainActor
    static func surfaces() -> [SurfaceSnapshot.Surface] {
        [
            .init("review-comments-split", "Review Changes: line comments, split", .populated,
                  widths: [820, 1180], height: 760, settleMs: 1500, prepare: seed, make: { screen(.split) }),
            .init("review-comments-inline", "Review Changes: line comments, inline", .populated,
                  widths: [820, 1180], height: 760, settleMs: 1500, prepare: seed, make: { screen(.inline) }),
            .init("review-comments-composer", "Review Changes: composer opened by keyboard", .populated,
                  widths: [820, 1180], height: 760, settleMs: 1500, prepare: seed,
                  interact: openComposer, make: { screen(.inline) }),
            .init("review-comments-send", "Review Changes: send sheet", .populated,
                  widths: [640], height: 560, settleMs: 1500, prepare: seed,
                  configure: { bridge in
                      SurfaceFixtures.populateBridge(bridge)
                      ChatPreviewModel.shared.selectSession(sessionId, fallbackProjectId: "prj_atlas")
                  }, make: {
                      AnyView(LineCommentSendSheet(sessionId: sessionId, cwd: SurfaceFixtures.project, onClose: {}))
                  }),
        ]
    }
}
