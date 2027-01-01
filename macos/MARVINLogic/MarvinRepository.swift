// MarvinRepository — where MARVIN's own repository is.
//
// The one place in the app that knows its address (a test reads the others):
// it moves when the name changes. The releases, the guides and the issues are
// there. The Homebrew tap is a second repository, and only holds the cask.

import Foundation

public enum MarvinRepository {
    private static let name = "RobertIlisei/MARVIN-Rust"

    public static let page = "https://github.com/\(name)"
    /// The choice of forms, which say what not to paste.
    public static let newIssue = "\(page)/issues/new/choose"
    public static let latestRelease = "https://api.github.com/repos/\(name)/releases/latest"

    /// The full name: another app is called `marvin` in Homebrew's own list, and
    /// Homebrew trusts a tap's cask by it. The first command is there because
    /// Homebrew looks at a tap by itself only once a day.
    public static let upgradeCommand = "brew update && brew upgrade --cask robertilisei/marvin/marvin-ai"

    public static func release(tag: String) -> String { "\(page)/releases/tag/\(tag)" }
    /// A document of the repository as the site shows it: "docs/guides/practice.md".
    public static func document(_ path: String) -> String { "\(page)/blob/main/\(path)" }
}
