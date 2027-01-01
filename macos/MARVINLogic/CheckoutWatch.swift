// CheckoutWatch: what a changed path means for one checkout.
//
// Source Control, the title bar's branch and the file tree each show a checkout,
// and other programs change it: a commit in a terminal, a merge by another tab.
// One stream of file events tells all three (`CheckoutWatcher` in the app); this
// says what an event is about, so that a branch of another tab does not read the
// working tree again and a build does not read anything.
//
// A linked worktree keeps its HEAD and its index in `<main>/.git/worktrees/<name>`
// and shares the branches, the tags and the stash with all the others.

import Foundation

/// Where git keeps a checkout's own state, and what all its checkouts share.
public struct GitDirs: Equatable, Sendable {
    public let own: String
    public let common: String

    public init(own: String, common: String) {
        self.own = own
        self.common = common
    }

    /// Nil when `path` is in no repository. Reads what git writes there, as git does.
    public static func find(for path: String) -> GitDirs? {
        var folder = URL(fileURLWithPath: realPath(path))
        while true {
            let mark = folder.appendingPathComponent(".git").path
            var isFolder: ObjCBool = false
            if FileManager.default.fileExists(atPath: mark, isDirectory: &isFolder) {
                let own = isFolder.boolValue ? mark : pointed(at: mark, after: "gitdir: ", from: folder)
                guard let own else { return nil }
                let common = pointed(at: own + "/commondir", after: "", from: URL(fileURLWithPath: own))
                return GitDirs(own: realPath(own), common: realPath(common ?? own))
            }
            guard folder.path != "/" else { return nil }
            folder.deleteLastPathComponent()
        }
    }

    private static func pointed(at file: String, after mark: String, from folder: URL) -> String? {
        guard let text = try? String(contentsOfFile: file, encoding: .utf8), text.hasPrefix(mark) else { return nil }
        let path = text.dropFirst(mark.count).trimmingCharacters(in: .newlines)
        guard !path.isEmpty else { return nil }
        return path.hasPrefix("/") ? path : folder.appendingPathComponent(path).standardizedFileURL.path
    }

    /// The path as the system reports it in file events.
    static func realPath(_ path: String) -> String {
        guard let resolved = realpath(path, nil) else { return path }
        defer { free(resolved) }
        return String(cString: resolved)
    }
}

public struct CheckoutChange: OptionSet, Hashable, Sendable {
    public let rawValue: Int
    public init(rawValue: Int) { self.rawValue = rawValue }

    /// A file that the file tree shows.
    public static let shown = CheckoutChange(rawValue: 1)
    /// A file that git may count as changed.
    public static let files = CheckoutChange(rawValue: 2)
    /// What is staged, or a merge, rebase, cherry-pick or revert that began or ended.
    public static let index = CheckoutChange(rawValue: 4)
    /// Another branch or commit is checked out.
    public static let head = CheckoutChange(rawValue: 8)
    /// A branch, a tag or a remote branch moved, in any checkout.
    public static let refs = CheckoutChange(rawValue: 16)
    public static let stash = CheckoutChange(rawValue: 32)
    /// Git wrote in a folder of its own; `GitMarks` says what.
    public static let lookAtGit = CheckoutChange(rawValue: 64)

    public static let git: CheckoutChange = [.index, .head, .refs, .stash]
    public static let everything: CheckoutChange = [.shown, .files, .git]
}

/// The files that say what git changed. The system reports the folder that was
/// written in, and for a commit, a stage and a merge that is the same one;
/// asking it for each file instead would bring an event for every file of a build.
public struct GitMarks: Equatable, Sendable {
    private struct Stamp: Equatable { let file: UInt64, size: Int64, seconds: Int, nanoseconds: Int }

    private static let own: [(String, CheckoutChange)] = [
        ("HEAD", .head), ("index", .index), ("MERGE_HEAD", .index), ("CHERRY_PICK_HEAD", .index), ("REVERT_HEAD", .index),
        ("rebase-merge", .index), ("rebase-apply", .index),
    ]
    /// `git stash drop stash@{3}` changes the list in the log alone.
    private static let common: [(String, CheckoutChange)] = [
        ("packed-refs", .refs), ("config", .refs), ("refs/stash", .stash), ("logs/refs/stash", .stash),
    ]

    private let stamps: [Stamp?]

    public init(_ git: GitDirs) {
        stamps = Self.own.map { Self.stamp(git.own + "/" + $0.0) } + Self.common.map { Self.stamp(git.common + "/" + $0.0) }
    }

    private static func stamp(_ path: String) -> Stamp? {
        var s = stat()
        guard lstat(path, &s) == 0 else { return nil }
        return Stamp(file: s.st_ino, size: s.st_size, seconds: s.st_mtimespec.tv_sec, nanoseconds: s.st_mtimespec.tv_nsec)
    }

    func changes(since old: GitMarks) -> CheckoutChange {
        zip(Self.own + Self.common, zip(stamps, old.stamps)).reduce(into: []) { out, next in
            if next.1.0 != next.1.1 { out.formUnion(next.0.1) }
        }
    }
}

public struct CheckoutWatch: Equatable, Sendable {
    public let path: String
    public let git: GitDirs?

    public init(path: String) {
        self.path = GitDirs.realPath(path)
        self.git = GitDirs.find(for: path)
    }

    /// Folders that programs fill and nobody commits. Shorter than the file
    /// tree's list: a `vendor` or `dist` that is not shown there can be committed.
    private static let generated: Set<String> = [
        ".git", "node_modules", ".next", ".turbo", ".venv", "venv", "__pycache__", ".parcel-cache", ".cache",
        ".pytest_cache", ".mypy_cache", ".ruff_cache", "target", "graphify-out", ".build", ".swiftpm", "DerivedData",
    ]
    /// In git's folder: of no interest here. `worktrees` holds the other checkouts.
    private static let gitStores: Set<String> = ["objects", "lfs", "worktrees", "modules", "hooks", "info", "fsmonitor--daemon"]

    /// What `changed`, a folder that something was written in, means here; empty when it means nothing.
    public func change(for changed: String) -> CheckoutChange {
        if let git, let parts = Self.below(git.own, changed) ?? Self.below(git.common, changed) {
            guard let first = parts.first else { return .lookAtGit }
            if first == "refs" { return parts.count == 1 ? [.refs, .lookAtGit] : .refs }
            if first == "reftable" { return .refs }
            return Self.gitStores.contains(first) ? [] : .lookAtGit
        }
        guard let parts = Self.below(path, changed), !FileSystemWatcher.isNestedCheckout(parts) else { return [] }
        var out: CheckoutChange = []
        if FileSystemWatcher.isShown(parts) { out.insert(.shown) }
        if !parts.contains(where: Self.generated.contains) { out.insert(.files) }
        return out
    }

    /// What a batch means; nil when the system no longer knows what changed.
    /// `marks` are git's files as they were last looked at, and are brought up to date.
    public func change(for batch: [String]?, marks: inout GitMarks?) -> CheckoutChange {
        var out: CheckoutChange = batch.map { $0.reduce(into: []) { $0.formUnion(change(for: $1)) } } ?? .everything
        guard batch == nil || out.remove(.lookAtGit) != nil else { return out }
        let now = git.map(GitMarks.init)
        if let now, let old = marks { out.formUnion(now.changes(since: old)) }
        marks = now
        return out
    }

    private static func below(_ folder: String, _ path: String) -> [String]? {
        guard path.hasPrefix(folder), path.utf8.count == folder.utf8.count || path.dropFirst(folder.count).hasPrefix("/") else { return nil }
        return path.dropFirst(folder.count).split(separator: "/").map(String.init)
    }

    /// The folders one stream has to watch for all of these: none twice.
    public static func places(for checkouts: [CheckoutWatch]) -> [String] {
        let all = Set(checkouts.flatMap { [$0.path, $0.git?.own, $0.git?.common].compactMap { $0 } })
        return all.filter { place in !all.contains { $0 != place && below($0, place) != nil } }.sorted()
    }

    /// Git's own stores, which every commit and fetch fills.
    public static func excluded(for checkouts: [CheckoutWatch]) -> [String] {
        Set(checkouts.compactMap { $0.git?.common }).sorted().flatMap { [$0 + "/objects", $0 + "/lfs"] }
    }
}

/// When a view of a checkout reads it again. One reading at a time: what changes
/// during one is news for the next, which starts after it. Hidden, it only
/// remembers.
public struct CheckoutPace {
    /// Git's changes are few and a person waits for them; files change all the time.
    public static let gitQuiet: TimeInterval = 0.5
    public static let gitGap: TimeInterval = 2

    private var git = ReloadPacer(quiet: Self.gitQuiet, gap: Self.gitGap)
    private var files = ReloadPacer()
    private var asked = false
    private var again: Date?
    public private(set) var unread: CheckoutChange = []
    public private(set) var isReading = false
    public var isVisible: Bool

    public init(isVisible: Bool) { self.isVisible = isVisible }

    public mutating func changed(_ change: CheckoutChange, at now: Date) {
        guard !change.isEmpty else { return }
        unread.formUnion(change)
        if !change.isDisjoint(with: .git) { git.event(at: now) }
        if change.contains(.files) { files.event(at: now) }
    }

    /// Read as soon as possible: a person asked, or another tree is shown.
    public mutating func ask(for change: CheckoutChange) {
        unread.formUnion(change)
        asked = true
    }

    /// Nil: nothing to read, or not now.
    public var due: Date? {
        guard isVisible, !isReading else { return nil }
        if asked { return .distantPast }
        return [git.due, files.due, again].compactMap { $0 }.min()
    }

    /// What to read.
    public mutating func start(at now: Date) -> CheckoutChange {
        defer { unread = [] }
        asked = false
        again = nil
        git.reloaded(at: now)
        files.reloaded(at: now)
        isReading = true
        return unread
    }

    /// `missed` is what a failed reading was about; it is tried again by itself.
    public mutating func finish(missed: CheckoutChange = [], at now: Date) {
        isReading = false
        guard !missed.isEmpty else { return }
        unread.formUnion(missed)
        again = now.addingTimeInterval(ReloadPacer.gap)
    }
}
