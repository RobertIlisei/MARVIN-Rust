// ClaudeCode — the program a turn runs on. The user installs it and keeps it up
// to date; the engine finds it (`rust/claude-cli/src/installed.rs`) and says in
// its own words why it cannot use one.

import Foundation

public enum ClaudeCode {
    /// What `turn.error` calls it (`rust/runner/src/friendly.rs`).
    public static let code = "claude-needed"
    public static let installPage = URL(string: "https://code.claude.com/docs/en/setup")!
    public static let link = "How to Install Claude Code"
    public static let headline = "MARVIN needs Claude Code for this. Nothing was sent."
    /// The engine looks for it again with every message.
    public static let button = "Check Again and Send"

    /// Where it is and which version, in one line.
    public static func inUse(version: String?, path: String?) -> String? {
        guard let path else { return nil }
        let short = (path as NSString).abbreviatingWithTildeInPath
        return version.map { "\($0) in \(short)" } ?? short
    }
}
