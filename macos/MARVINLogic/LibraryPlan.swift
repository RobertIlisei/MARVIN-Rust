// LibraryPlan — the rules behind the Skills and Plugins screens.
//
// Both screens answer the same three questions: what is installed and is it on
// here, what has a newer version, what else could I add. They used to answer all
// three in one scroll of up to six groups. Now each question is a tab, and both
// screens are one layout (`macos/MARVIN/PaneLibrary.swift`) with different words.
// This file decides what goes where, what is counted, what a filter finds and
// when the detail sits beside the list; the layout only draws it.

import Foundation

/// The three views, in reading order.
public enum LibraryTab: String, CaseIterable, Sendable {
    case installed, updates, browse
}

/// What the last check or update said about one entry.
public enum LibraryUpdate: Equatable, Sendable {
    /// Nothing known, or up to date.
    case none
    /// A newer version is upstream. The versions are known for plugins only.
    case waiting(from: String?, to: String?)
    /// Updated since the app started.
    case done
    /// The update did not work, with the server's reason.
    case failed(String)
    /// Its source did not answer. Nothing to do now.
    case silent(String)
    /// Its source has it no more, with the engine's reason.
    case gone(String)
}

/// Something wrong with an installed entry.
public struct LibraryIssue: Equatable, Sendable {
    /// The loader skipped it: it is installed, and it is not doing anything.
    public let blocked: Bool
    /// A sentence: the engine writes it for a log, lower case and with backticks.
    public let reason: String
    public init(blocked: Bool, reason: String) {
        self.blocked = blocked
        let plain = reason.replacingOccurrences(of: ":`", with: "`").replacingOccurrences(of: "`", with: "")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        self.reason = plain.prefix(1).uppercased() + plain.dropFirst()
    }

    /// The cause without its explanation, for a row: "Frontmatter has no description".
    public var cause: String { reason.components(separatedBy: " \u{2014} ").first ?? reason }
}

/// What MARVIN does not load from a plugin (`leftOut` of the engine).
public struct PluginLeftOut: Equatable, Sendable {
    /// Why nothing of it is loaded; nil when only parts are left out.
    public let whole: LibraryIssue?
    /// "bin, monitors", without the hooks, which have a line of their own.
    public let parts: String?

    public init(_ all: [String]?) {
        let whole = "the whole plugin: "
        let why = all?.first { $0.hasPrefix(whole) }
        self.whole = why.map { LibraryIssue(blocked: true, reason: String($0.dropFirst(whole.count))) }
        let rest = (all ?? []).filter { !$0.hasPrefix(whole) && $0 != "hooks" && !$0.isEmpty }
        parts = rest.isEmpty ? nil : rest.joined(separator: ", ")
    }
}

public struct LibraryEntry: Equatable, Sendable {
    public enum Place: Equatable, Sendable {
        case installed(on: Bool)
        /// Not installed; `group` is the key of a `LibraryGroup`.
        case offered(group: String)
    }

    public let id: String
    public let name: String
    /// One line about it; empty when there is none.
    public let summary: String
    public let publisher: String
    /// Further words a filter finds it by.
    public let keywords: [String]
    public let place: Place
    public let issue: LibraryIssue?
    public let update: LibraryUpdate
    /// It has no recorded source, and MARVIN has one to propose.
    public let proposed: Bool

    public init(id: String, name: String, summary: String, publisher: String = "", keywords: [String] = [],
                place: Place, issue: LibraryIssue? = nil, update: LibraryUpdate = .none, proposed: Bool = false) {
        self.id = id; self.name = name; self.summary = summary; self.publisher = publisher
        self.keywords = keywords; self.place = place; self.issue = issue; self.update = update; self.proposed = proposed
    }

    public var isInstalled: Bool { if case .installed = place { return true } else { return false } }
    public var isWaiting: Bool { if case .waiting = update { return true } else { return false } }
    public var silence: String? { if case .silent(let why) = update { return why } else { return nil } }
    public var isGone: Bool { if case .gone = update { return true } else { return false } }
    public var failure: String? { if case .failed(let why) = update { return why } else { return nil } }
}

// MARK: - The mark before a name

/// The one state a row shows. Most rows show none; that is the point. Each mark
/// has its own shape and its own words, so colour is never the only cue.
public enum LibraryMark: Equatable, Sendable {
    case notLoaded, updateFailed, advice, updateWaiting

    /// The most urgent state wins.
    public static func of(_ e: LibraryEntry) -> LibraryMark? {
        if e.issue?.blocked == true { return .notLoaded }
        if e.failure != nil { return .updateFailed }
        if e.issue != nil { return .advice }
        if e.isWaiting { return .updateWaiting }
        return nil
    }

    public var symbol: String {
        switch self {
        case .notLoaded: return "exclamationmark.triangle.fill"
        case .updateFailed: return "exclamationmark.arrow.triangle.2.circlepath"
        case .advice: return "exclamationmark.triangle"
        case .updateWaiting: return "arrow.up.circle.fill"
        }
    }

    public var words: String {
        switch self {
        case .notLoaded: return "Not loaded"
        case .updateFailed: return "Update failed"
        case .advice: return "Loaded, with a warning"
        case .updateWaiting: return "Update available"
        }
    }
}

// MARK: - Groups

/// A named group of offers: a marketplace, or a kind of suggestion.
public struct LibraryGroup: Equatable, Sendable {
    public let key: String
    public let title: String
    /// Drawn even with no rows, because it carries an action ("Discover").
    public let keepWhenEmpty: Bool
    public init(key: String, title: String, keepWhenEmpty: Bool = false) {
        self.key = key; self.title = title; self.keepWhenEmpty = keepWhenEmpty
    }
}

public struct LibrarySection: Equatable, Sendable {
    /// Stable: also the key of the remembered open or closed state.
    public let key: String
    public let title: String
    public let ids: [String]
    public let startsCollapsed: Bool
}

public enum LibraryPlan {
    /// More rows than this in "Off in this project" and the group starts closed:
    /// what is off here is the part a person came for least often.
    public static let offOpenLimit = 12

    /// The groups of one tab. An empty group is left out, not drawn as a header
    /// over nothing. A filter in Browse ranks across the groups, so its answer is
    /// one list.
    public static func sections(_ tab: LibraryTab, _ entries: [LibraryEntry], offers: [LibraryGroup] = [],
                                filter: String = "") -> [LibrarySection] {
        let shown = entries.filter { matches($0, filter) }
        func ids(_ include: (LibraryEntry) -> Bool) -> [String] { shown.filter(include).sorted(by: byName).map(\.id) }
        func section(_ key: String, _ title: String, _ ids: [String], collapsed: Bool = false) -> LibrarySection? {
            ids.isEmpty ? nil : LibrarySection(key: key, title: title, ids: ids, startsCollapsed: collapsed)
        }
        switch tab {
        case .installed:
            let blocked = ids { $0.isInstalled && $0.issue?.blocked == true }
            let failed = ids { $0.isInstalled && $0.issue?.blocked != true && $0.failure != nil }
            let healthy = { (e: LibraryEntry) in e.issue?.blocked != true && e.failure == nil }
            let on = ids { $0.place == .installed(on: true) && healthy($0) }
            let off = ids { $0.place == .installed(on: false) && healthy($0) }
            return [
                section("attention", "Needs attention", blocked + failed),
                section("enabled", "On in this project", on),
                section("available", "Off in this project", off, collapsed: off.count > offOpenLimit),
            ].compactMap { $0 }
        case .updates:
            return [
                section("waiting", "Ready to update", ids { $0.isInstalled && $0.isWaiting }),
                section("failed", "Could not be updated", ids { $0.isInstalled && $0.failure != nil }),
                section("proposed", "Sources to confirm", ids { $0.isInstalled && $0.proposed }),
                section("gone", "Gone from its source", ids { $0.isInstalled && $0.isGone }),
                section("done", "Updated", ids { $0.isInstalled && $0.update == .done }),
                section("silent", "No answer", ids { $0.isInstalled && $0.silence != nil }, collapsed: true),
            ].compactMap { $0 }
        case .browse:
            let offered = shown.filter { !$0.isInstalled }
            if PaneFilter.isActive(filter) {
                let ranked = offered.sorted { a, b in
                    let (x, y) = (rank(a, filter), rank(b, filter))
                    return x == y ? byName(a, b) : x < y
                }
                return [section("matches", "Best matches", ranked.map(\.id))].compactMap { $0 }
            }
            return offers.compactMap { g in
                let rows = offered.filter { $0.place == .offered(group: g.key) }.sorted(by: byName).map(\.id)
                if rows.isEmpty && !g.keepWhenEmpty { return nil }
                return LibrarySection(key: g.key, title: g.title, ids: rows, startsCollapsed: false)
            }
        }
    }

    private static func byName(_ a: LibraryEntry, _ b: LibraryEntry) -> Bool {
        let c = a.name.localizedCaseInsensitiveCompare(b.name)
        return c == .orderedSame ? a.id < b.id : c == .orderedAscending
    }

    // MARK: Filter

    public static func matches(_ e: LibraryEntry, _ filter: String) -> Bool {
        PaneFilter.matches(filter, in: [e.name, e.summary, e.publisher] + e.keywords)
    }

    /// Name first, then name or publisher contains, then a word somewhere in the
    /// prose: "sec" lists `security-pack` before one that mentions security.
    static func rank(_ e: LibraryEntry, _ filter: String) -> Int {
        let q = filter.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        let name = e.name.lowercased()
        if name.hasPrefix(q) { return 0 }
        if name.contains(q) || e.publisher.lowercased().contains(q) { return 1 }
        return 2
    }

    /// A filter looks at one tab, so it says when another tab has matches too.
    public static func matchesElsewhere(_ tab: LibraryTab, _ entries: [LibraryEntry], filter: String) -> [(tab: LibraryTab, count: Int)] {
        guard PaneFilter.isActive(filter) else { return [] }
        let found = entries.filter { matches($0, filter) }
        let installed = found.filter(\.isInstalled).count
        let counts: [(tab: LibraryTab, count: Int)] = [(.installed, installed), (.browse, found.count - installed)]
        return counts.filter { $0.tab != tab && $0.count > 0 }
    }

    // MARK: Counts

    public static func waitingCount(_ entries: [LibraryEntry]) -> Int {
        entries.filter { $0.isInstalled && $0.isWaiting }.count
    }

    /// "Updates 8"; at zero the number goes, not a bold 0.
    public static func tabTitle(_ tab: LibraryTab, browse: String, waiting: Int) -> String {
        switch tab {
        case .installed: return "Installed"
        case .updates: return waiting > 0 ? "Updates \(PaneBadge.text(waiting))" : "Updates"
        case .browse: return browse
        }
    }

    // MARK: An Updates tab with nothing in it

    /// Four different truths; one "no updates" would hide three of them.
    public enum UpdatesIdle: Equatable, Sendable {
        case nothingInstalled, nothingToCheck, notChecked(Int), upToDate(Int)
    }

    public static func updatesIdle(installed: Int, checkable: Int, checked: Bool) -> UpdatesIdle {
        if installed == 0 { return .nothingInstalled }
        if checkable == 0 { return .nothingToCheck }
        return checked ? .upToDate(checkable) : .notChecked(checkable)
    }
}

// MARK: - One column or two

public enum LibraryLayout {
    /// From here the detail sits beside the list. Below, it takes the list's place.
    public static let splitFrom: Double = 640
    public static let listMinimum: Double = 280
    public static let listMaximum: Double = 400
    /// The widest a detail's content gets: about 80 characters of 13 pt text.
    public static let detailMaximum: Double = 600

    /// The list's width beside a detail, or nil for one column.
    public static func listWidth(in width: Double) -> Double? {
        guard width >= splitFrom else { return nil }
        return min(max((width * 0.4).rounded(), listMinimum), listMaximum)
    }
}

// MARK: - Where the person is

public struct LibraryPlace: Equatable, Sendable {
    public private(set) var tab: LibraryTab
    public var filter: String
    /// Each tab keeps its own selected row.
    private var selections: [LibraryTab: String]
    /// One column only: the detail has taken the list's place.
    public private(set) var detailOpen: Bool

    public init(tab: LibraryTab = .installed, selection: String? = nil, detailOpen: Bool = false, filter: String = "") {
        self.tab = tab; self.filter = filter; self.detailOpen = detailOpen
        self.selections = selection.map { [tab: $0] } ?? [:]
    }

    public var selection: String? {
        get { selections[tab] }
        set { selections[tab] = newValue }
    }

    public mutating func go(to tab: LibraryTab) { self.tab = tab; detailOpen = false }
    public mutating func open(_ id: String) { selection = id; detailOpen = true }
    public mutating func back() { detailOpen = false }

    /// Bring one entry into view wherever it is now, for example the plugin that
    /// was just installed. A filter that would hide it goes.
    public mutating func reveal(_ id: String, in tab: LibraryTab) { filter = ""; go(to: tab); open(id) }

    /// The entry whose detail is on screen: beside the list the selected one, in
    /// one column only an opened one. Nil beside the list draws the overview.
    public func shown(in ids: [String], split: Bool) -> String? {
        guard split || detailOpen else { return nil }
        return selection.flatMap { ids.contains($0) ? $0 : nil }
    }
}

// MARK: - Nothing selected

/// What the space beside the list says while no row is selected. The numbers are
/// the lengths of the list's own groups, so the two can never disagree.
public struct LibraryOverview: Equatable, Sendable {
    public let installed: Int
    /// Rows under Needs attention, and the first of them.
    public let attention: Int
    public let firstAttention: String?
    public let on: Int
    public let off: Int
    public let waiting: Int

    public init(_ entries: [LibraryEntry]) {
        let groups = LibraryPlan.sections(.installed, entries)
        func ids(_ key: String) -> [String] { groups.first { $0.key == key }?.ids ?? [] }
        installed = entries.filter(\.isInstalled).count
        attention = ids("attention").count
        firstAttention = ids("attention").first
        on = ids("enabled").count
        off = ids("available").count
        waiting = LibraryPlan.waitingCount(entries)
    }
}

// MARK: - A waiting update in words

extension LibraryUpdate {
    /// What a waiting update moves from and to: versions when both are known and
    /// differ, else how old the installed copy is. Never an invented version.
    public func line(fetched: String?) -> String? {
        guard case .waiting(let from, let to) = self else { return nil }
        if let from, let to, !from.isEmpty, !to.isEmpty, from != to { return "\(from) → \(to)" }
        if let fetched, !fetched.isEmpty { return "Your copy is from \(FriendlyDate.day(fetched))" }
        return "A newer version is upstream"
    }

    /// The same as a sentence, for the detail.
    public func sentence(fetched: String?) -> String? {
        guard case .waiting(let from, let to) = self else { return nil }
        if let from, let to, !from.isEmpty, !to.isEmpty, from != to {
            return "Update available. Your copy is \(from), the newest is \(to)."
        }
        if let fetched, !fetched.isEmpty { return "Update available. Your copy is from \(FriendlyDate.day(fetched))." }
        return "Update available."
    }
}
