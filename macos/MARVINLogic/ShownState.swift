// ShownState: "Stage All & Commit" takes the files the panel showed, or nothing.
//
// A plain commit sends the state it showed and the engine compares it. Here the
// panel stages first, so what it showed no longer is; what is staged now must
// still be files that it listed.

import Foundation

public enum ShownState {
    /// A folder that git has never seen is one row, `new/`, for all that is in it.
    public static func covers(staged: [String], shown: [String]) -> Bool {
        let files = Set(shown)
        let folders = shown.filter { $0.hasSuffix("/") }
        return staged.allSatisfy { path in files.contains(path) || folders.contains { path.hasPrefix($0) } }
    }

    /// One line about what git has begun and not finished in the shown checkout.
    public static func says(operation: String?) -> String? {
        switch operation {
        case "merge": return "A merge is open here. A commit concludes it with everything that is staged."
        case "rebase": return "A rebase is open here. A commit becomes a part of it."
        case "cherry-pick": return "A cherry-pick is open here. A commit concludes it with everything that is staged."
        case "revert": return "A revert is open here. A commit concludes it with everything that is staged."
        case "am": return "Patches are being applied here (git am)."
        case let other?: return "Git has something open here: \(other)."
        case nil: return nil
        }
    }

    /// The Sync button: it pulls and pushes, so it says how much.
    public static func syncLabel(behind: Int, ahead: Int) -> String {
        (["Sync"] + [behind > 0 ? "\(behind)↓" : nil, ahead > 0 ? "\(ahead)↑" : nil].compactMap { $0 }).joined(separator: " ")
    }
}
