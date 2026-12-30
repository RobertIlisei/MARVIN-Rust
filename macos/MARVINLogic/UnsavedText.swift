// UnsavedText — nothing drops unsaved editor text without asking.
//
// The question, what happens to buffers when the editor or the project is left,
// where an open file goes on a rename, and what a refused write says. Pure, so
// each decision is test-pinned.

import Foundation

public enum LeaveReason: Equatable, Sendable {
    /// `systemEnds`: the Mac shuts down, restarts or logs the user out.
    case quit(RunningWork, systemEnds: Bool = false)
    case switchProject
    case closeEditors
}

public enum LeaveChoice: Equatable, Sendable {
    case saveAll, cancel, discard, quitAnyway
}

public struct LeavePrompt: Equatable, Sendable {
    public struct Button: Equatable, Sendable {
        public let title: String
        public let choice: LeaveChoice
        public let destructive: Bool
    }
    public let title: String
    public let message: String
    /// In alert order: the first answers Return.
    public let buttons: [Button]
    /// Quits by itself after so many seconds, so that a Mac that shuts down is
    /// not held up by a question nobody sees. Never with unsaved text.
    public var quitsAfter: Int?

    private static let maxNames = 5
    private static let patience = 20

    /// The one question to ask, or nil when leaving costs nothing.
    public static func make(unsaved: [String], reason: LeaveReason) -> LeavePrompt? {
        var work = RunningWork(), systemEnds = false
        if case .quit(let running, let ends) = reason { (work, systemEnds) = (running, ends) }
        guard !unsaved.isEmpty else {
            guard let headline = work.headline else { return nil }
            var lines = listed(work.tabs.map(\.name)) + ["", work.stops]
            if systemEnds { lines.append("Without an answer, MARVIN quits in \(patience) seconds.") }
            return LeavePrompt(
                title: headline,
                message: lines.joined(separator: "\n"),
                buttons: [.init(title: "Cancel", choice: .cancel, destructive: false),
                          .init(title: "Quit", choice: .quitAnyway, destructive: true)],
                quitsAfter: systemEnds ? patience : nil)
        }
        let names = displayNames(unsaved)
        var lines = names.count > 1 ? listed(names) + [""] : []
        lines.append("Your changes are lost if you discard them.")
        if let headline = work.headline { lines.append("\(headline) \(work.stops)") }
        return LeavePrompt(
            title: names.count == 1
                ? "Save the changes to \(names[0])?"
                : "Save the changes to \(names.count) files?",
            message: lines.joined(separator: "\n"),
            buttons: [.init(title: "Save All", choice: .saveAll, destructive: false),
                      .init(title: "Cancel", choice: .cancel, destructive: false),
                      .init(title: "Discard Changes", choice: .discard, destructive: true)])
    }

    private static func listed(_ names: [String]) -> [String] {
        names.prefix(maxNames) + (names.count > maxNames ? ["and \(names.count - maxNames) more"] : [])
    }

    /// File names, with the folder added where two are alike.
    private static func displayNames(_ paths: [String]) -> [String] {
        let names = paths.map { ($0 as NSString).lastPathComponent }
        return zip(paths, names).map { path, name in
            guard names.filter({ $0 == name }).count > 1 else { return name }
            let folder = ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent
            return "\(folder)/\(name)"
        }
    }
}

extension Dictionary where Key == String, Value == EditorBuffer {
    /// The paths whose text exists only in the editor, in a stable order.
    public var unsavedPaths: [String] { filter { $0.value.isDirty }.keys.sorted() }
    /// What is on disk can be read again; only unsaved text is worth keeping.
    public mutating func dropSaved() { self = filter { $0.value.isDirty } }
}

public enum EditorPaths {
    /// Where an open file is after `from` became `to` (a file or a folder);
    /// nil when it did not move.
    public static func moved(_ path: String, from: String, to: String) -> String? {
        if path == from { return to }
        guard path.hasPrefix(from + "/") else { return nil }
        return to + path.dropFirst(from.count)
    }
}

/// What the files service's refusals of a write say to a person.
public enum SaveFailureText {
    private static let sentences: [(code: String, text: String)] = [
        ("EACCES", "MARVIN does not have permission for this file or folder."),
        ("EPERM", "macOS does not allow MARVIN to change this file or folder."),
        ("EROFS", "This disk or folder is read-only."),
        ("ENOSPC", "The disk is full."),
        ("EISDIR", "A folder has this name, so a file cannot be written here."),
    ]

    public static func isMissing(status: Int, body: String?) -> Bool {
        status == 404 && json(body)?["error"] as? String == "not-found"
    }

    /// One sentence for a system error the route answered with, else nil. The
    /// raw text stays in the body for the log and the tooltip.
    public static func plain(body: String?) -> String? {
        guard let obj = json(body), obj["error"] as? String == "io-error" else { return nil }
        let code = obj["code"] as? String
        let detail = obj["detail"] as? String ?? ""
        return sentences.first { $0.code == code || detail.contains("\($0.code):") }?.text
    }

    /// The service's own words for a failure `plain` rewrote.
    public static func raw(body: String?) -> String? {
        plain(body: body) == nil ? nil : json(body)?["detail"] as? String
    }

    private static func json(_ body: String?) -> [String: Any]? {
        guard let data = body?.data(using: .utf8) else { return nil }
        return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
    }
}
