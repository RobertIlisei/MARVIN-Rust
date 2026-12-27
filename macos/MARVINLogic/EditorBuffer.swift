// EditorBuffer — one open file in the editor, and which screen its state shows.
//
// Pure, so the rules that protect unsaved text are test-pinned.

import Foundation

public struct EditorBuffer: Equatable, Sendable {
    public private(set) var path: String
    public private(set) var content: String
    /// What is on disk as far as we know: the dirty baseline.
    public private(set) var originalContent: String
    /// Sent with the next save, so the engine can tell a stale one.
    public private(set) var mtime: Double
    public private(set) var size: Int
    /// Saving a truncated read would overwrite the unread tail.
    public let truncated: Bool
    public let isBinary: Bool
    /// Shown for display only: it lies outside the project, and the save
    /// route would refuse it.
    public let readOnly: Bool
    public private(set) var isSaving = false
    /// Set only when there is no text to show. A failed save is not this.
    public private(set) var loadError: String?
    public private(set) var saveProblem: SaveProblem?
    /// The service's own words behind `.failed`, for the tooltip.
    public private(set) var failureDetail: String?
    /// The file was deleted and has not been written since: unsaved whatever
    /// the text is, until a save lands or the file turns up again.
    private var isOnlyCopy = false

    public enum SaveProblem: Equatable, Sendable {
        case failed(String)
        case changedOnDisk
        case reloadFailed(String)
        /// The file was deleted: the editor holds the only copy.
        case missing
    }

    public init(path: String, content: String, mtime: Double, size: Int,
                truncated: Bool = false, isBinary: Bool = false, readOnly: Bool = false) {
        self.path = path
        self.content = content
        self.originalContent = content
        self.mtime = mtime
        self.size = size
        self.truncated = truncated
        self.isBinary = isBinary
        self.readOnly = readOnly
    }

    public static func loadFailed(path: String, message: String) -> EditorBuffer {
        var buffer = EditorBuffer(path: path, content: "", mtime: 0, size: 0)
        buffer.loadError = message
        return buffer
    }

    public enum Screen: Equatable, Sendable {
        case binary
        case loadError(String)
        case editor
    }

    public var screen: Screen {
        if isBinary { return .binary }
        if let loadError { return .loadError(loadError) }
        return .editor
    }

    public var isDirty: Bool { content != originalContent || isOnlyCopy }
    public var canEdit: Bool { !isBinary && loadError == nil && !truncated && !readOnly }
    /// Whether a write may go out at all: Overwrite and a save on close ask
    /// this, Save and auto save also want something unsaved.
    public var canStartSave: Bool { canEdit && !isSaving }
    public var canSave: Bool { isDirty && canStartSave }
    /// A file that changed on disk or was deleted waits for the user: an auto
    /// save would only run into the same answer after every pause in typing.
    public var allowsAutoSave: Bool {
        canSave && saveProblem != .changedOnDisk && saveProblem != .missing
    }

    /// Typing keeps the notice: the text is still not on disk. Undoing back
    /// to the baseline leaves nothing a failed save could have lost.
    public mutating func edit(_ text: String) {
        content = text
        if !isDirty, case .failed = saveProblem { saveProblem = nil }
    }

    /// The problem stays until the save answers, so it does not blink away.
    public mutating func beginSave() { isSaving = true }

    /// `written` is what was sent, which the user may have typed past since.
    public mutating func saveSucceeded(written: String, mtime: Double, size: Int) {
        isSaving = false
        originalContent = written
        self.mtime = mtime
        self.size = size
        saveProblem = nil
        isOnlyCopy = false
    }

    public mutating func saveFailed(_ message: String, detail: String? = nil) {
        isSaving = false
        saveProblem = .failed(message)
        failureDetail = detail
    }

    public mutating func saveFoundMissing() {
        isSaving = false
        saveProblem = .missing
        isOnlyCopy = true
    }

    /// The file or a folder above it was renamed: the text goes along. A save
    /// in flight was for the old path, so its answer is not waited for.
    public mutating func moved(to newPath: String) {
        path = newPath
        isSaving = false
    }

    public mutating func saveFoundDiskChange() {
        isSaving = false
        saveProblem = .changedOnDisk
        isOnlyCopy = false
    }

    /// Reload and Revert give up the edits only once the new text is here. With
    /// nothing unsaved to protect, a failed reload is a failed load.
    public mutating func reloadFailed(_ message: String) {
        guard isDirty else {
            self = .loadFailed(path: path, message: message)
            return
        }
        isSaving = false
        // Still deleted: that is the thing to act on.
        if saveProblem != .missing { saveProblem = .reloadFailed(message) }
    }
}

/// What the strip above the text says after a save that did not happen.
public struct EditorSaveNotice: Equatable, Sendable {
    public enum Action: Equatable, Sendable {
        /// Save again.
        case retry
        /// Ask: reload from disk, or overwrite.
        case resolve
        /// Write the deleted file back.
        case recreate
    }
    public let message: String
    public let action: Action?
    public let canDismiss: Bool
    public var detail: String? = nil
}

extension EditorBuffer {
    public var notice: EditorSaveNotice? {
        switch saveProblem {
        case nil:
            return nil
        case .failed(let reason):
            return EditorSaveNotice(
                message: "Not saved. \(reason)", action: .retry, canDismiss: true, detail: failureDetail)
        case .missing:
            return EditorSaveNotice(
                message: "Not saved. This file no longer exists.", action: .recreate, canDismiss: false)
        case .changedOnDisk:
            return EditorSaveNotice(
                message: "Not saved. This file changed on disk after you opened it.",
                action: .resolve, canDismiss: false)
        case .reloadFailed(let reason):
            return EditorSaveNotice(
                message: "Could not reload from disk, so your unsaved text is kept. \(reason)",
                action: nil, canDismiss: true)
        }
    }

    public mutating func dismissNotice() {
        guard notice?.canDismiss == true else { return }
        saveProblem = nil
    }
}
