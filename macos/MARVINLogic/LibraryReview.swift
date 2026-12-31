// LibraryReview — the rules of the one sheet for every update that waits, in
// Skills and in Plugins (ADR-0154): when there is a review and not an "Update
// All", which group a row is in, what is ticked at the start, what is new in
// plain words, and what a tick is worth once something has changed.

import Foundation

/// One reason to look before saying yes, as the engine names it.
public struct LibraryPoint: Decodable, Equatable, Sendable {
    public let kind: String
    public let path: String
    public let detail: String
    /// Of an address: who is reached, by how many links, and whether the
    /// installed version names that site already.
    public let site: String?
    public let count: Int?
    public let known: Bool?

    public init(kind: String, path: String, detail: String, site: String? = nil, count: Int? = nil, known: Bool? = nil) {
        self.kind = kind; self.path = path; self.detail = detail; self.site = site; self.count = count; self.known = known
    }

    /// All of it, for the detail: "SKILL.md: docs.example/start".
    public var line: String {
        let said = path.isEmpty ? detail : "\(path): \(detail)"
        guard known == true, let site else { return said }
        return "\(said) (your version names \(site) too)"
    }
}

public enum LibraryReview {
    /// In the order of the sheet.
    public enum Group: String, CaseIterable, Sendable {
        case text, runs, mine

        public var title: String {
            switch self {
            case .text: return "Text and links"
            case .runs: return "Scripts, programs, hooks, MCP servers, settings, hidden characters"
            case .mine: return "Changed on this Mac"
            }
        }

        public var note: String {
            switch self {
            case .text: return "Instructions that MARVIN reads, and places they name."
            case .runs: return "These can run something, allow more, or hide text. Look at the difference, then tick what you want."
            case .mine: return "The new version would replace your copy. MARVIN keeps yours, and Go Back brings it back."
            }
        }
    }

    public static func group(of row: LibraryRow) -> Group {
        if row.local != .clean { return .mine }
        return row.attention.allSatisfy { $0 == "address" } ? .text : .runs
    }

    /// The groups that have rows.
    public static func groups(_ rows: [LibraryRow]) -> [(group: Group, rows: [LibraryRow])] {
        Group.allCases.map { g in (g, rows.filter { group(of: $0) == g }) }.filter { !$0.rows.isEmpty }
    }

    // MARK: In the pane

    /// The button over the rows that wait. `reviews`: it opens the sheet.
    public static func button(_ rows: [LibraryRow], filtering: Bool) -> (title: String, reviews: Bool) {
        if rows.contains(where: \.wantsALook) { return ("Review \(rows.count)\u{2026}", true) }
        return (filtering ? "Update These \(rows.count)" : "Update All", false)
    }

    /// Why there is no Update All; nil when there is.
    public static func why(_ rows: [LibraryRow]) -> String? {
        let n = rows.filter(\.wantsALook).count
        guard n > 0 else { return nil }
        let who = rows.count == 1 ? "It brings" : n == 1 ? "1 of these \(rows.count) brings" : "\(n) of these \(rows.count) bring"
        return "\(who) new links, scripts or settings, or you changed your copy. So you review \(rows.count == 1 ? "it" : "them") before anything is installed."
    }

    // MARK: What is new

    /// Found by an engine that named only the kinds.
    public static func lacksWords(_ rows: [LibraryRow]) -> Bool { rows.contains { !$0.attention.isEmpty && $0.points.isEmpty } }

    /// One phrase per kind of thing, what runs first and links last.
    public static func words(_ row: LibraryRow) -> [String] {
        if row.attention.isEmpty { return ["Only its text changed"] }
        if row.points.isEmpty { return [capital(LibraryAttention.list(row.attention))] }
        var out: [String] = []
        func of(_ kind: String) -> [LibraryPoint] { row.points.filter { $0.kind == kind } }
        func files(_ kind: String, _ one: String) {
            let all = of(kind), new = all.filter { $0.detail == "added" }.count
            if new > 0 { out.append(count(new, "new \(one)")) }
            if all.count > new { out.append(count(all.count - new, "changed \(one)")) }
        }
        files("script", "script")
        let programs = of("program").count
        if programs > 0 { out.append("\(count(programs, "file")) that \(programs == 1 ? "is" : "are") not text") }
        for kind in ["hook", "mcp", "settings"] where !of(kind).isEmpty { out.append("New or changed \(LibraryAttention.word(kind))") }
        out += of("tools").map { "It allows itself more: \($0.detail)" }
        files("command", "command")
        files("agent", "agent")
        out += hidden(of("hidden").map(\.path))
        let links = of("link").count
        if links > 0 { out.append("\(count(links, "file")) that \(links == 1 ? "points" : "point") to another file") }
        let long = Set(of("long").map(\.path)).count
        if long > 0 { out.append("Text too long to show in \(count(long, "file"))") }
        out += addresses(of("address"))
        let named: Set = ["script", "program", "hook", "mcp", "settings", "tools", "command", "agent", "hidden", "link", "long", "address"]
        out += row.points.filter { !named.contains($0.kind) }.map { "\($0.kind): \($0.detail)" }
        return out
    }

    private static func addresses(_ points: [LibraryPoint]) -> [String] {
        func links(_ some: [LibraryPoint]) -> Int { some.reduce(0) { $0 + ($1.count ?? 1) } }
        func sites(_ some: [LibraryPoint]) -> String {
            let all = some.map { $0.site ?? $0.detail }
            let first = all.prefix(3).joined(separator: ", ")
            return all.count > 3 ? "\(first) and \(all.count - 3) more" : first
        }
        let new = points.filter { $0.known != true }, more = points.filter { $0.known == true }
        var out: [String] = []
        if !new.isEmpty {
            out.append("\(count(links(new), "new link"))\(new.count > 1 ? " to \(new.count) sites" : ""): \(sites(new))")
        }
        if !more.isEmpty { out.append("\(count(links(more), "more link")) to \(sites(more)), which your version names too") }
        return out
    }

    private static func hidden(_ paths: [String]) -> [String] {
        guard !paths.isEmpty else { return [] }
        let tests = paths.filter(isTest).count
        let said = "Hidden characters in \(count(paths.count, "file"))"
        if tests == 0 { return [said] }
        if paths.count == 1 { return ["\(said), a test"] }
        return ["\(said), \(tests == paths.count ? "all" : "\(tests)") of them tests"]
    }

    /// A file that checks the others, by where it is or how it is called.
    static func isTest(_ path: String) -> Bool {
        let parts = path.lowercased().split(separator: "/").map(String.init)
        guard let file = parts.last else { return false }
        if parts.dropLast().contains(where: { ["test", "tests", "__tests__", "spec", "testdata"].contains($0) }) { return true }
        return file.hasPrefix("test_") || [".test.", ".spec.", "_test."].contains { file.contains($0) }
    }

    private static func count(_ n: Int, _ one: String) -> String { "\(n) \(one)\(n == 1 ? "" : "s")" }
    private static func capital(_ text: String) -> String { text.prefix(1).uppercased() + text.dropFirst() }

    // MARK: Installing

    /// Whether `fetched` is what the sheet showed of `row`. Anything else is
    /// looked at again, and nothing is installed.
    public static func mayGo(_ row: LibraryRow, _ fetched: LibraryPreview) -> Bool {
        row.tree == fetched.tree && row.local.rawValue == fetched.local
            && Set(fetched.attention.map(\.kind)).isSubset(of: row.attention)
    }
}

/// What the user ticked. A tick is worth nothing once the version, the reasons
/// to look or the copy on this Mac are not the ones that were on screen.
public struct LibraryTicks: Equatable, Sendable {
    private var marks: [String: String] = [:]

    /// Only text and links are ticked at the start.
    public init(_ rows: [LibraryRow]) {
        for row in rows where LibraryReview.group(of: row) == .text { set(row, to: true) }
    }

    private static func mark(_ row: LibraryRow) -> String? {
        guard let tree = row.tree, !tree.isEmpty else { return nil }
        return ([tree, row.local.rawValue] + row.attention).joined(separator: " ")
    }

    public func isOn(_ row: LibraryRow) -> Bool { marks[row.id] != nil && marks[row.id] == Self.mark(row) }

    public mutating func set(_ row: LibraryRow, to on: Bool) { marks[row.id] = on ? Self.mark(row) : nil }

    /// The user's own changes are decided one by one, never by a group.
    public mutating func set(_ group: LibraryReview.Group, _ rows: [LibraryRow], to on: Bool) {
        guard group != .mine else { return }
        for row in rows where LibraryReview.group(of: row) == group { set(row, to: on) }
    }

    public func going(_ rows: [LibraryRow]) -> [LibraryRow] { rows.filter(isOn) }
}

/// The question before something leaves this Mac because its source is gone.
public struct LibraryRemoval: Equatable, Sendable {
    public let title: String
    public let text: String
    public let button: String

    public static func of(_ row: LibraryRow) -> LibraryRemoval {
        if row.kind == "plugin" {
            return LibraryRemoval(
                title: "Remove \(row.name)?",
                text: "MARVIN takes it out of the list that MARVIN and Claude Code share, so neither loads it. Its source no longer has it, so it cannot be installed again from there.",
                button: "Remove")
        }
        let shared = row.isProjects ? "It is part of this project, so everybody who works on the project loses it with your next commit."
            : "Claude Code uses the same folder, so it loses the skill too."
        return LibraryRemoval(title: "Remove \(row.name)?", text: "Its folder goes to the Trash, where you can take it back. \(shared)", button: "Move to Trash")
    }
}
