// RewindPlan — the pure half of "Rewind to here" (ADR-0144): what the sidecar
// answered, which of the three choices can run, and what the sheet and the
// transcript marker say. No UI, no network.

import Foundation

public enum RewindScope: String, CaseIterable, Sendable {
    case both, conversation, files

    public var title: String {
        switch self {
        case .both: return "Conversation and files"
        case .conversation: return "Conversation only"
        case .files: return "Files only"
        }
    }

    public var includesFiles: Bool { self != .conversation }
    public var includesConversation: Bool { self != .files }
}

public struct RewindSkippedFile: Decodable, Equatable, Sendable {
    public let path: String
    public let reason: String
}

/// `action: "preview"` of `/api/sessions/rewind`.
public struct RewindPreview: Decodable, Equatable, Sendable {
    public struct Conversation: Decodable, Equatable, Sendable {
        public let available: Bool
        public let reason: String?
        public let hiddenMessages: Int
        /// Nothing precedes the message: the model starts from an empty history.
        public let fresh: Bool
    }

    public struct Change: Decodable, Equatable, Sendable {
        public let path: String
        /// "restore" | "recreate" | "delete"
        public let action: String

        public var verb: String {
            switch action {
            case "delete": return "delete"
            case "recreate": return "bring back"
            default: return "restore"
            }
        }
    }

    public struct Files: Decodable, Equatable, Sendable {
        public let available: Bool
        public let reason: String?
        public let changes: [Change]
        public let skipped: [RewindSkippedFile]
        public let notCaptured: [String]
        /// Echoed on apply, so nothing runs against a list the user did not see.
        public let token: String
    }

    public let turnId: String
    public let message: String
    public let conversation: Conversation
    public let files: Files

    public static func decode(_ data: Data) -> RewindPreview? {
        try? JSONDecoder().decode(RewindPreview.self, from: data)
    }

    /// Why `scope` cannot run, or nil when it can.
    public func unavailable(_ scope: RewindScope) -> String? {
        if scope.includesConversation, !conversation.available {
            return conversation.reason ?? "The conversation cannot be rewound."
        }
        if scope.includesFiles {
            if !files.available { return files.reason ?? "The files cannot be rewound." }
            if files.changes.isEmpty { return "No file needs restoring since that message." }
        }
        return nil
    }

    public var defaultScope: RewindScope? {
        [.both, .conversation, .files].first { unavailable($0) == nil }
    }

    /// What the sheet says about the chosen scope, one fact per line.
    public func notes(for scope: RewindScope) -> [String] {
        var out: [String] = []
        if scope.includesConversation {
            let n = conversation.hiddenMessages
            out.append("\(n == 1 ? "This message" : "This message and the \(n - 1) after it") and every reply are hidden from the chat and from the model. The message goes back into the composer.")
            out.append("The task plan and project memory stay as they are.")
        } else {
            out.append("The conversation stays. MARVIN is told the files were restored.")
        }
        if scope.includesFiles {
            out.append("Commits, branches and the git index are not touched. Ignored files and secrets were never captured.")
        } else {
            out.append("Files stay as they are now.")
        }
        return out
    }
}

/// `action: "apply"` / `"undo"` of `/api/sessions/rewind`.
public struct RewindResult: Decodable, Equatable, Sendable {
    public let message: String
    public let conversation: Bool
    public let restored: [String]
    public let skipped: [RewindSkippedFile]

    public static func decode(_ data: Data) -> RewindResult? {
        try? JSONDecoder().decode(RewindResult.self, from: data)
    }
}

/// The "rewound here" row of a transcript.
public enum RewindMarker {
    private static func files(_ n: Int) -> String { n == 1 ? "1 file" : "\(n) files" }

    public static func text(scope: String, restored: Int, skipped: Int) -> String {
        let kept = skipped > 0 ? ", \(skipped) left as \(skipped == 1 ? "it is" : "they are")" : ""
        switch RewindScope(rawValue: scope) {
        case .conversation: return "Rewound here: conversation only, files unchanged"
        case .files: return "Files rewound to an earlier message: \(files(restored)) restored\(kept)"
        default: return "Rewound here: conversation and files, \(files(restored)) restored\(kept)"
        }
    }

    public static func undone(restored: Int) -> String {
        restored > 0 ? "Rewind undone: \(files(restored)) brought back" : "Rewind undone"
    }
}
