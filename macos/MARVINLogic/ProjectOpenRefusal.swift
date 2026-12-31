// ProjectOpenRefusal — what the user reads when a project was not opened.
//
// The engine's own reason comes through `ErrorText.plain`; here is only what
// the app sees before it asks.

import Foundation

public enum ProjectOpenRefusal {
    public static func title(_ name: String) -> String { "“\(name)” was not opened" }

    /// Why nothing at this place can be a project; nil when it can. `isFolder`: nil when nothing is there.
    public static func reason(isFolder: Bool?) -> String? {
        switch isFolder {
        case true: return nil
        case false: return "This is a file, not a folder. Open the project's folder."
        case nil: return "The folder is not there any more."
        }
    }
}
