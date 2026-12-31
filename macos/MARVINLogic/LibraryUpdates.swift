// LibraryUpdates — what the engine knows about newer versions of the installed
// skills and plugins, and the words the panes, the rail and the "What's New"
// sheet use for it (ADR-0154).
//
// The engine decides what waits, what deserves a look and what may be installed.
// This file reads its answers (`/api/library/…`) and turns them into rows and
// sentences; the views only draw them.

import Foundation

/// A version as far as it is known.
public struct LibraryVersion: Decodable, Equatable, Sendable {
    public let version: String?
    public let commit: String?
    public let date: String?

    public init(version: String? = nil, commit: String? = nil, date: String? = nil) {
        self.version = version; self.commit = commit; self.date = date
    }

    /// "1.4.0", or the start of the commit. Never an invented one.
    public var name: String? {
        if let version, !version.isEmpty, version != "unknown" { return version }
        return shortCommit
    }

    public var shortCommit: String? { commit.flatMap { $0.isEmpty ? nil : String($0.prefix(7)) } }

    /// "1.4.0, commit 3f2a91c, 2 Oct 2026"; nil when nothing is known.
    public func long(calendar: Calendar = .current) -> String? {
        var parts: [String] = []
        if let name { parts.append(name == shortCommit ? "commit \(name)" : name) }
        if let shortCommit, name != shortCommit { parts.append("commit \(shortCommit)") }
        if let date, !date.isEmpty { parts.append(FriendlyDate.day(date, calendar: calendar)) }
        return parts.isEmpty ? nil : parts.joined(separator: ", ")
    }
}

/// One installed skill or plugin, as the engine lists it.
public struct LibraryRow: Decodable, Equatable, Sendable, Identifiable {
    public struct Origin: Decodable, Equatable, Sendable {
        public let label: String
        public let url: String?
        public init(label: String, url: String? = nil) { self.label = label; self.url = url }
    }

    /// Where it seems to come from. Nothing is recorded until the user confirms.
    public struct Proposal: Decodable, Equatable, Sendable {
        public let from: String
        public let label: String
        /// The content is the same as the installed one.
        public let same: Bool
        public init(from: String, label: String, same: Bool) { self.from = from; self.label = label; self.same = same }
    }

    public struct Kept: Decodable, Equatable, Sendable, Identifiable {
        public let id: String
        public let at: String
        public let version: LibraryVersion
        public init(id: String, at: String, version: LibraryVersion) { self.id = id; self.at = at; self.version = version }
    }

    public enum State: String, Sendable {
        case update, current, skipped, held, unchecked, offline, gone, refused, yours, linked
    }

    public enum Local: String, Sendable { case clean, changed, unknown }

    public let id: String
    public let kind: String
    public let name: String
    public let state: State
    public let reason: String?
    /// The source did not answer the last time; what is shown is from before.
    public let quiet: Bool
    public let source: Origin?
    public let proposal: Proposal?
    public let from: LibraryVersion
    public let to: LibraryVersion?
    /// Names exactly the content that waits.
    public let tree: String?
    public let attention: [String]
    /// The same with its places and numbers; empty from an engine that names only kinds.
    public let points: [LibraryPoint]
    public let local: Local
    public let auto: Bool
    /// When it last updated by itself.
    public let autoAt: String?
    public let hold: Bool
    public let kept: [Kept]

    public init(id: String, kind: String = "skill", name: String, state: State, reason: String? = nil, quiet: Bool = false,
                source: Origin? = nil, proposal: Proposal? = nil, from: LibraryVersion = LibraryVersion(),
                to: LibraryVersion? = nil, tree: String? = nil, attention: [String] = [], points: [LibraryPoint] = [], local: Local = .clean,
                auto: Bool = false, autoAt: String? = nil, hold: Bool = false, kept: [Kept] = []) {
        self.id = id; self.kind = kind; self.name = name; self.state = state; self.reason = reason; self.quiet = quiet
        self.source = source; self.proposal = proposal; self.from = from; self.to = to; self.tree = tree
        self.attention = attention; self.points = points; self.local = local; self.auto = auto; self.autoAt = autoAt; self.hold = hold; self.kept = kept
    }

    private enum Key: String, CodingKey {
        case id, kind, name, state, reason, quiet, source, proposal, from, to, tree, attention, points, local, auto, autoAt, hold, kept
    }

    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decode(String.self, forKey: .kind)
        name = try c.decode(String.self, forKey: .name)
        // A word this app does not know is not "up to date".
        state = State(rawValue: try c.decode(String.self, forKey: .state)) ?? .unchecked
        reason = try c.decodeIfPresent(String.self, forKey: .reason)
        quiet = try c.decodeIfPresent(Bool.self, forKey: .quiet) ?? false
        source = try c.decodeIfPresent(Origin.self, forKey: .source)
        proposal = try c.decodeIfPresent(Proposal.self, forKey: .proposal)
        from = try c.decodeIfPresent(LibraryVersion.self, forKey: .from) ?? LibraryVersion()
        to = try c.decodeIfPresent(LibraryVersion.self, forKey: .to)
        tree = try c.decodeIfPresent(String.self, forKey: .tree)
        attention = try c.decodeIfPresent([String].self, forKey: .attention) ?? []
        points = try c.decodeIfPresent([LibraryPoint].self, forKey: .points) ?? []
        local = Local(rawValue: try c.decodeIfPresent(String.self, forKey: .local) ?? "") ?? .unknown
        auto = try c.decodeIfPresent(Bool.self, forKey: .auto) ?? false
        autoAt = try c.decodeIfPresent(String.self, forKey: .autoAt)
        hold = try c.decodeIfPresent(Bool.self, forKey: .hold) ?? false
        kept = try c.decodeIfPresent([Kept].self, forKey: .kept) ?? []
    }

    /// The id the engine gives a skill in `folder`.
    public static func skillID(folder: String, inProject: Bool) -> String { (inProject ? "project:" : "skill:") + folder }
    public static func pluginID(key: String) -> String { "plugin:" + key }

    /// A skill kept in the project. Nothing updates it but the user.
    public var isProjects: Bool { id.hasPrefix("project:") }
    public var hasSource: Bool { source != nil && state != .linked }

    /// Nobody updates it without reading first: "Update All" leaves it out.
    public var wantsALook: Bool { !attention.isEmpty || local != .clean }

    // MARK: Words

    /// What the row shows. A source that is silent is a quiet line; one that has
    /// it no more is said until the user has decided.
    public var update: LibraryUpdate {
        switch state {
        case .update: return .waiting(from: from.name, to: to?.name)
        case .gone: return .gone(reason ?? "")
        case .offline, .refused: return .silent(reason ?? "The source did not answer.")
        default: return .none
        }
    }

    /// Under the name in Updates: "1.4.0 → 1.5.0 · scripts, new addresses".
    public func line(fetched: String?) -> String? {
        guard let move = update.line(fetched: fetched) else { return nil }
        var parts = [move]
        if !attention.isEmpty { parts.append(LibraryAttention.list(attention)) }
        if local == .changed { parts.append("you changed it") }
        return parts.joined(separator: " \u{00B7} ")
    }

    /// One phrase for the detail's table.
    public var standing: String {
        switch state {
        case .update: return to?.name.map { "\($0) is ready" } ?? "A newer version is ready"
        case .current: return quiet ? "Up to date when its source last answered" : "Up to date"
        case .skipped: return "You skipped the newest version"
        case .held: return reason.map { "MARVIN stopped asking. \($0)" } ?? "Stays on this version"
        case .unchecked: return "Not looked at yet"
        case .offline: return "Its source did not answer. MARVIN tries again tomorrow"
        case .gone, .refused: return reason ?? "Its source did not answer"
        case .yours: return kind == "plugin" ? "No source" : "Yours, no source"
        case .linked: return "Kept in another folder, so MARVIN leaves it alone"
        }
    }

    /// What it means that the source has it no more; nil in any other state.
    /// The engine's reason is in `standing`.
    public var goneNote: String? {
        state == .gone ? "Its source no longer has it, so there will be no updates. Your copy on this Mac keeps working." : nil
    }

    /// An update nobody clicked is said where the versions are.
    public var byItself: String? { autoAt.map { "Updated by itself on \(FriendlyDate.day($0)). Go Back brings the version before." } }

    /// "Looks like it comes from github.com/example/skills"; the reason it says so
    /// is `proposalWhy`.
    public var proposalSentence: String? {
        guard hasSource == false, let proposal else { return nil }
        return "Looks like it comes from \(Self.address(proposal.label))."
    }

    public var proposalWhy: String? {
        guard let proposal else { return nil }
        let why: String
        switch proposal.from {
        case "marketplace": why = "Claude Code installed it from this marketplace."
        case "lock-file": why = "The skills installer noted this address."
        case "git": why = "Its folder is a Git checkout of this address."
        case "plugin": why = "An installed plugin holds the same skill."
        case "repository": why = "The repository you named has it."
        default: why = "A file on this Mac says so."
        }
        return proposal.same ? "\(why) The content is the same." : why
    }

    /// An address without the part every address has.
    public static func address(_ url: String) -> String { url.hasPrefix("https://") ? String(url.dropFirst(8)) : url }
}

/// What deserves a look before an update is installed, in plain words.
public enum LibraryAttention {
    public static func word(_ kind: String) -> String {
        switch kind {
        case "script": return "scripts"
        case "program": return "programs"
        case "mcp": return "MCP servers"
        case "hook": return "hooks"
        case "command": return "commands"
        case "agent": return "agents"
        case "tools": return "more tools"
        case "settings": return "settings"
        case "address": return "new addresses"
        case "link": return "links"
        case "hidden": return "hidden characters"
        case "long": return "text too long to show"
        default: return kind
        }
    }

    /// Each kind once, in the engine's order: "scripts, new addresses".
    public static func list(_ kinds: [String]) -> String {
        var seen: Set<String> = []
        return kinds.filter { seen.insert($0).inserted }.map(word).joined(separator: ", ")
    }

    /// Why a kind is listed, for the sheet.
    public static func meaning(_ kind: String) -> String {
        switch kind {
        case "script": return "Code that MARVIN may run when it follows the skill."
        case "program": return "A file that is not text, so its content cannot be shown."
        case "mcp": return "A program or address that gives MARVIN tools. Each call asks you."
        case "hook": return "Commands that run by themselves. MARVIN does not load a plugin's hooks; Claude Code does."
        case "command": return "New or changed slash commands."
        case "agent": return "New or changed agents."
        case "tools": return "It allows itself tools it did not have."
        case "settings": return "It changes settings or adds programs."
        case "address": return "The text names a place on the web it did not name before."
        case "link": return "A file that points to another file."
        case "hidden": return "The text has characters you cannot see. They can hide instructions."
        case "long": return "Part of it is not shown here."
        default: return ""
        }
    }
}

/// Everything the panes and the rail show. Read from disk by the engine; asking
/// for it contacts nobody.
public struct LibraryState: Decodable, Equatable, Sendable {
    public let look: Bool
    public let checkedAt: String?
    public let checking: Bool
    public let items: [LibraryRow]

    public init(look: Bool = true, checkedAt: String? = nil, checking: Bool = false, items: [LibraryRow] = []) {
        self.look = look; self.checkedAt = checkedAt; self.checking = checking; self.items = items
    }

    public func row(_ id: String) -> LibraryRow? { items.first { $0.id == id } }
    public func rows(of kind: String) -> [LibraryRow] { items.filter { $0.kind == kind } }
    /// The number on the rail: what waits, without what is skipped or held.
    public func waiting(_ kind: String) -> Int { items.filter { $0.kind == kind && $0.state == .update }.count }
    /// Rows with a source to ask.
    public func checkable(_ kind: String) -> Int { rows(of: kind).filter(\.hasSource).count }
    public func proposed(_ kind: String) -> [LibraryRow] { rows(of: kind).filter { $0.proposalSentence != nil } }
}

/// What the "What's New" sheet shows, and what the user's yes is about.
public struct LibraryPreview: Decodable, Equatable, Sendable {
    public struct File: Decodable, Equatable, Sendable {
        public let path: String
        /// "added", "changed" or "removed".
        public let change: String
    }

    public struct Text: Decodable, Equatable, Sendable, Identifiable {
        public let path: String
        public let text: String
        public let added: Int
        public let removed: Int
        public let cut: Bool
        public var id: String { path }
    }

    public let id: String
    public let name: String
    public let source: String
    public let from: LibraryVersion
    public let to: LibraryVersion
    /// The digests of the content that was shown and of the installed copy.
    public let tree: String
    public let base: String
    public let local: String
    public let files: [File]
    public let texts: [Text]
    public let attention: [LibraryPoint]

    /// The points under one heading per kind, in the engine's order.
    public var groups: [(kind: String, points: [LibraryPoint])] {
        var order: [String] = []
        for p in attention where !order.contains(p.kind) { order.append(p.kind) }
        return order.map { kind in (kind, attention.filter { $0.kind == kind }) }
    }

    /// "3 files: 1 new, 2 changed".
    public var filesLine: String {
        func n(_ change: String) -> Int { files.filter { $0.change == change }.count }
        let parts = [(n("added"), "new"), (n("changed"), "changed"), (n("removed"), "removed")]
            .filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }
        guard !parts.isEmpty else { return "No file is different." }
        return "\(files.count) file\(files.count == 1 ? "" : "s"): \(parts.joined(separator: ", "))"
    }

    /// The question about the copy here; nil when it is as it was fetched.
    public var question: String? {
        switch LibraryRow.Local(rawValue: local) ?? .unknown {
        case .clean: return nil
        case .changed: return "You changed the copy on this Mac. Keep yours, or take the new version? Yours is kept, and Go Back brings it back."
        case .unknown: return "MARVIN has no record of what was fetched here, so it cannot tell whether you changed the copy on this Mac. The copy is kept, and Go Back brings it back."
        }
    }
}

/// A run of "Update All", counted for one sentence at its end.
public struct LibraryBulk: Equatable, Sendable {
    public private(set) var updated = 0
    /// Not installed because they deserve a look, by name.
    public private(set) var left: [String]
    /// Not installed because they are not what the review showed any more.
    public private(set) var moved: [String] = []
    public private(set) var failed: [String] = []

    /// `rows` in the order of the list; the ones to read first never start.
    public init(_ rows: [LibraryRow]) { left = rows.filter(\.wantsALook).map(\.name) }

    public static func going(_ rows: [LibraryRow]) -> [LibraryRow] { rows.filter { !$0.wantsALook && $0.tree != nil } }

    /// `status` is the engine's word for one row.
    public mutating func record(_ name: String, status: String) {
        switch status {
        case "updated": updated += 1
        case "left-out": left.append(name)
        case "moved": moved.append(name)
        default: failed.append(name)
        }
    }

    public var isClean: Bool { left.isEmpty && moved.isEmpty && failed.isEmpty }

    public func outcome(one: String) -> (headline: String, detail: String?) {
        let headline = "Updated \(updated) \(one)\(updated == 1 ? "" : "s")."
        var detail: [String] = []
        if !failed.isEmpty { detail.append("Could not be updated: \(failed.joined(separator: ", ")).") }
        if !moved.isEmpty { detail.append("Changed since you looked, so not installed: \(moved.joined(separator: ", ")).") }
        if !left.isEmpty { detail.append("Left for you to look at: \(left.joined(separator: ", ")).") }
        return (headline, detail.isEmpty ? nil : detail.joined(separator: " "))
    }
}
