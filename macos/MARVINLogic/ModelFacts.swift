// ModelFacts — what a model id says about the model while no list is at hand.
//
// The engine answers from the provider's list first and from the same table by
// family (`rust/base/src/models.rs`) when the list has no figure. The app reads
// the list for its menus; this is what it shows until the list has arrived, and
// for a model the list does not name.

import Foundation

public enum ModelFacts {
    /// The families with a tier of their own, costliest first.
    public static let tiers = ["fable", "opus", "sonnet", "haiku"]

    /// Every effort level, lightest first.
    public static let effortLevels = ["low", "medium", "high", "xhigh", "max"]

    /// Family and version of a Claude id. A version the id does not carry reads
    /// as the newest of the family.
    static func parse(_ id: String) -> (family: String, major: Int, minor: Int)? {
        let bare = id.lowercased().split(separator: "/").last.map(String.init) ?? ""
        guard bare.hasPrefix("claude-") else { return nil }
        let parts = bare.dropFirst("claude-".count)
            .prefix { $0 != "[" && $0 != ":" && $0 != "@" }
            .split(whereSeparator: { $0 == "-" || $0 == "." })
            .map(String.init)
        guard let at = parts.firstIndex(where: { (tiers + ["mythos"]).contains($0) }) else { return nil }
        // A date is no version: a version number has one or two digits.
        func numbers(_ slice: ArraySlice<String>) -> [Int] {
            slice.prefix { $0.count <= 2 && Int($0) != nil }.compactMap(Int.init)
        }
        // `claude-3-5-sonnet-…` carries its version before the name.
        let before = numbers(parts[..<at])
        let version = before.isEmpty ? numbers(parts[(at + 1)...]) : before
        return (parts[at], version.first ?? Int.max, version.count > 1 ? version[1] : (version.isEmpty ? Int.max : 0))
    }

    private static func atLeast(_ id: String, _ floors: [String: (Int, Int)]) -> Bool {
        guard let model = parse(id), let floor = floors[model.family] else { return false }
        return (model.major, model.minor) >= floor
    }

    private static let long: [String: (Int, Int)] = [
        "fable": (0, 0), "mythos": (0, 0), "opus": (4, 7), "sonnet": (5, 0), "haiku": (5, 5),
    ]

    /// The window in tokens. `[1m]` asks for the long one by name.
    public static func contextWindow(_ id: String) -> Int {
        let lower = id.lowercased()
        if lower.contains("[1m]") || lower.contains("-1m") || lower.contains("1m]") { return 1_000_000 }
        return atLeast(id, long) ? 1_000_000 : 200_000
    }

    /// The effort levels of a model. No id is the default model, which has all.
    public static func efforts(_ id: String?) -> [String] {
        guard let id, !id.isEmpty else { return effortLevels }
        if atLeast(id, long) { return effortLevels }
        if atLeast(id, ["opus": (4, 6), "sonnet": (4, 6)]) { return ["low", "medium", "high", "max"] }
        return ["low", "medium", "high"]
    }

    /// The levels as the provider's list gives them, else by the id. The list
    /// does not know the marker of the long window.
    public static func efforts(_ id: String?, listed: [String: [String]]) -> [String] {
        guard let id, !id.isEmpty else { return effortLevels }
        let bare = id.hasSuffix("[1m]") ? String(id.dropLast(4)) : id
        let known = effortLevels.filter { listed[bare]?.contains($0) == true }
        return known.isEmpty ? efforts(id) : known
    }

    /// `efforts` of every model in an answer of `GET /api/models` that has them;
    /// nil when it is no such answer.
    public static func listedEfforts(_ data: Data) -> [String: [String]]? {
        guard let json = try? JSONDecoder().decode(SupervisorJSON.self, from: data), case .array(let models) = json["models"] else { return nil }
        return Dictionary(models.compactMap { m in m["id"].words.map { ($0, m["efforts"].texts) } }.filter { !$1.isEmpty }, uniquingKeysWith: { a, _ in a })
    }

    /// The level that runs when `level` is picked: itself, or the highest one
    /// the model has below it.
    public static func effort(_ level: String, among levels: [String]) -> String {
        guard let at = effortLevels.firstIndex(of: level) else { return level }
        return effortLevels[...at].last(where: levels.contains) ?? level
    }
}
