// MarvinRepository — where MARVIN's own repository is.
//
// The one place in the app that knows its address (a test reads the others):
// it moves when the name changes.

import Foundation

public enum MarvinRepository {
    private static let name = "RobertIlisei/MARVIN"

    public static let page = "https://github.com/\(name)"
    public static let newIssue = "\(page)/issues/new"
    public static let latestRelease = "https://api.github.com/repos/\(name)/releases/latest"

    public static func release(tag: String) -> String { "\(page)/releases/tag/\(tag)" }
    /// A document of the repository as the site shows it: "docs/guides/practice.md".
    public static func document(_ path: String) -> String { "\(page)/blob/main/\(path)" }
}
