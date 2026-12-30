// LibrarySync — which project a list or a switch belongs to
// (Skills, Plugins).
//
// The panes talk to the server while the person goes on: another project opens,
// another switch moves. Two rules keep an answer from doing harm, and they are
// here, not in the panes, so that tests can hold them:
//
//   - an answer counts only for the project it was asked for, while that project
//     is open, and never over a newer answer;
//   - switches are saved one after another, each from the state the one before it
//     left, because a save sends the whole list of what is on.

import Foundation

public struct LibrarySync: Sendable {
    /// A list being read. Hand it back with the answer.
    public struct Read: Sendable {
        public let project: String
        let number: Int
        let writes: Int
    }

    /// One save: everything that is on afterwards, for the project it was made in.
    public struct Write: Equatable, Sendable {
        public let project: String
        public let name: String
        public let on: Bool
        public let enabled: [String]
    }

    private struct Switches: Sendable {
        /// What the server has, as far as we know.
        var saved: Set<String> = []
        /// Moved by the person, not saved yet. The first one may be on its way.
        var waiting: [(name: String, on: Bool)] = []
        var sending = false
        /// Counts saves started and ended, so a read knows that one crossed it.
        var writes = 0
    }

    /// The project the list on screen was READ for. Not the one asked for last.
    public private(set) var readFor: String?
    private var switches: [String: Switches] = [:]
    private var lastRead = 0
    private var lastAnswer = 0

    public init() {}

    // MARK: Reading the list

    /// The list on screen is the open project's. Nothing may be written from it
    /// otherwise.
    public func shows(_ open: String?) -> Bool { open != nil && readFor == open }

    public mutating func startRead(of project: String) -> Read {
        lastRead += 1
        return Read(project: project, number: lastRead, writes: switches[project]?.writes ?? 0)
    }

    /// False when the answer must be dropped: its project is no longer open, or a
    /// later read has answered already.
    public mutating func finishRead(_ read: Read, enabled: Set<String>, open: String?) -> Bool {
        guard isCurrent(read, open: open) else { return false }
        lastAnswer = read.number
        readFor = read.project
        var s = switches[read.project] ?? Switches()
        // A save that crossed this read is newer than what the read saw.
        if s.writes == read.writes, s.waiting.isEmpty { s.saved = enabled }
        switches[read.project] = s
        return true
    }

    /// The same question for a read that failed.
    public func isCurrent(_ read: Read, open: String?) -> Bool {
        read.project == open && read.number > lastAnswer
    }

    // MARK: Switches

    /// What a switch shows: where the person put it, also while that is being saved.
    public func isOn(_ name: String, in project: String?) -> Bool {
        guard let project, let s = switches[project] else { return false }
        return s.waiting.last { $0.name == name }?.on ?? s.saved.contains(name)
    }

    /// False when the list on screen is not the open project's: it must not move.
    public mutating func turn(_ name: String, on: Bool, open: String?) -> Bool {
        guard shows(open), let open else { return false }
        switches[open, default: Switches()].waiting.append((name, on))
        return true
    }

    /// The next save of this project; nil while one is on its way or none is left.
    public mutating func nextWrite(in project: String) -> Write? {
        guard var s = switches[project], !s.sending, let change = s.waiting.first else { return nil }
        s.sending = true
        s.writes += 1
        switches[project] = s
        let enabled = change.on ? s.saved.union([change.name]) : s.saved.subtracting([change.name])
        return Write(project: project, name: change.name, on: change.on, enabled: enabled.sorted())
    }

    /// A refused save leaves the state as it was: its switch goes back, and the
    /// ones after it are saved without it.
    public mutating func finishWrite(_ write: Write, saved: Bool) {
        guard var s = switches[write.project], s.sending else { return }
        s.sending = false
        s.writes += 1
        s.waiting.removeFirst()
        if saved { s.saved = Set(write.enabled) }
        switches[write.project] = s
    }

    // MARK: Words

    /// " in atlas" when a message is about a project that is no longer open.
    public static func elsewhere(_ project: String?, open: String?) -> String {
        guard let project, project != open else { return "" }
        return " in \((project as NSString).lastPathComponent)"
    }
}
