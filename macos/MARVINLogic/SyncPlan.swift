// SyncPlan: what a click on Sync may do, in Source Control and in the status bar.
//
// The button pulls and then pushes. Pushing is the part that others see, so it
// is asked about once, with the number of commits, the branch and the remote.

import Foundation

public enum SyncPlan: Equatable, Sendable {
    /// Nothing was sent; the sentence says why.
    case refused(String)
    case ask(SourceControlConfirmText)
    case pullOnly

    /// The remote that the engine pushes to when none is named.
    public static let remote = "origin"

    public init(branch: String?, upstream: String?, ahead: Int, hasChanges: Bool) {
        guard let branch else { self = .refused("No branch is checked out, so there is nothing to sync."); return }
        guard let upstream else { self = .refused("\(branch) has no upstream yet. Publish the branch first."); return }
        // The engine pulls into a clean tree only; asking first would promise a push that never comes.
        guard !hasChanges else {
            self = .refused("There are uncommitted changes, and Sync pulls first. Commit, stash or discard them, then sync. Nothing was pulled or pushed.")
            return
        }
        guard ahead > 0 else { self = .pullOnly; return }
        let commits = ahead == 1 ? "1 commit" : "\(ahead) commits"
        let place = "\(Self.remote)/\(branch)"
        self = .ask(SourceControlConfirmText(
            title: "Push \(commits) of \(branch) to \(Self.remote)?",
            message: (place == upstream ? "" : "New commits come from \(upstream). ") + "Yours go to \(place), where others can see them.",
            confirmLabel: "Push"))
    }
}
