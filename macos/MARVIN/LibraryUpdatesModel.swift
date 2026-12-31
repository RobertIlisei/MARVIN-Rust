// LibraryUpdatesModel — what is known about newer versions of the installed
// skills and plugins, and the user's acts on it (ADR-0154).
//
// One model for both panes, the rail and Settings, because the engine keeps one
// list. Reading it contacts nobody; the engine looks at the sources by itself
// once a day. Every act is the user's own hand, so it goes out with the app's
// key (`UserKey`): a tab or another program cannot send it.

import Foundation
import MARVINLogic
import Observation

@MainActor
@Observable
final class LibraryUpdatesModel {
    static let shared = LibraryUpdatesModel()

    /// Why the engine said no. `code` is what the sheet acts on.
    struct Refusal: LocalizedError {
        let code: String
        let message: String
        var errorDescription: String? { message }
        /// What was shown is no longer what would be installed.
        var asksForAnotherLook: Bool { code == "moved" }
    }

    private(set) var state = LibraryState()
    /// The project the list was read for; the skills kept in a project are in it.
    private(set) var project: String?
    private(set) var checking = false
    /// Row ids with an act under way.
    private(set) var busy: Set<String> = []
    /// "Update All" is at entry `done` of `total`.
    private(set) var bulk: (done: Int, total: Int)?
    /// What this session's updates did, by row id. A row of a project counts for
    /// that project only.
    private var outcomes: [String: LibraryUpdate] = [:]
    private var lastRead = 0
    /// The snapshot harness holds a state still.
    private let isSeeded: Bool

    init() { isSeeded = false }

    init(seed: LibraryState, project: String?) {
        isSeeded = true
        state = seed
        self.project = project
    }

    var checkedAt: Date? { state.checkedAt.flatMap(FriendlyDate.parse) }
    var isIdle: Bool { !checking && bulk == nil && busy.isEmpty }

    func row(_ id: String) -> LibraryRow? { state.row(id) }

    /// What the row shows: this session's outcome while nothing newer is known.
    func update(of row: LibraryRow) -> LibraryUpdate {
        guard let outcome = outcomes[key(row.id, project)] else { return row.update }
        switch (outcome, row.state) {
        case (.done, .current): return .done
        case (.failed, _): return outcome
        default: return row.update
        }
    }

    private func key(_ id: String, _ project: String?) -> String {
        id.hasPrefix("project:") ? "\(project ?? "") \(id)" : id
    }

    // MARK: Reading

    /// Read what is known. Never contacts a source.
    func load(project: String?) async {
        guard !isSeeded else { return }
        lastRead += 1
        let read = lastRead
        var comps = URLComponents(url: ServerConfig.baseURL.appendingPathComponent("api/library/updates"), resolvingAgainstBaseURL: false)!
        if let project { comps.queryItems = [URLQueryItem(name: "workDir", value: project)] }
        guard let url = comps.url else { return }
        var req = URLRequest(url: url)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        guard let (data, response) = try? await UserKey.send(req),
              (response as? HTTPURLResponse)?.statusCode == 200,
              let answer = try? JSONDecoder().decode(LibraryState.self, from: data),
              read == lastRead else { return }
        state = answer
        self.project = project
    }

    /// Keep the count on the rail true while the app is open: the engine's daily
    /// look and another window's acts change it too.
    func follow(project: String?) async {
        while !Task.isCancelled {
            await load(project: project)
            try? await Task.sleep(for: .seconds(state.checking ? 5 : 300))
        }
    }

    private struct Answer: Decodable {
        let state: LibraryState?
        let results: [Result]?
        let found: Int?
        let recorded: Int?

        struct Result: Decodable {
            let id: String
            let status: String
            let error: String?
        }
    }

    // MARK: Acts

    /// Ask the sources now. `ids` nil asks all of them.
    func check(_ ids: [String]? = nil, project: String?) async throws {
        guard !checking else { return }
        checking = true
        defer { checking = false }
        var body: [String: Any] = [:]
        if let ids { body["ids"] = ids }
        for id in ids ?? state.items.map(\.id) { outcomes[key(id, project)] = nil }
        try await act("check", body, project: project, timeout: 900)
    }

    func preview(_ id: String, project: String?) async throws -> LibraryPreview {
        busy.insert(id)
        defer { busy.remove(id) }
        let data = try await send("preview", ["id": id], project: project, timeout: 180)
        return try JSONDecoder().decode(LibraryPreview.self, from: data)
    }

    /// Install exactly what `shown` showed.
    func install(_ shown: LibraryPreview, replaceMine: Bool, project: String?) async throws {
        busy.insert(shown.id)
        defer { busy.remove(shown.id) }
        do {
            try await act("apply", ["id": shown.id, "tree": shown.tree, "base": shown.base, "replace": replaceMine], project: project)
            outcomes[key(shown.id, project)] = .done
        } catch {
            let refusal = error as? Refusal
            if refusal?.asksForAnotherLook != true { outcomes[key(shown.id, project)] = .failed(ErrorText.plain(error)) }
            throw error
        }
    }

    /// Update the rows that need no look, one after another. A failure does not
    /// stop the others.
    func installAll(_ rows: [LibraryRow], project: String?) async -> LibraryBulk {
        var run = LibraryBulk(rows)
        let going = LibraryBulk.going(rows)
        guard bulk == nil, !going.isEmpty else { return run }
        defer { bulk = nil }
        for (i, row) in going.enumerated() {
            bulk = (i, going.count)
            busy.insert(row.id)
            defer { busy.remove(row.id) }
            let k = key(row.id, project)
            do {
                let answer = try await act("apply", ["all": [["id": row.id, "tree": row.tree ?? ""]]], project: project)
                let result = answer.results?.first
                run.record(row.name, status: result?.status ?? "failed")
                switch result?.status {
                case "updated": outcomes[k] = .done
                case "left-out": outcomes[k] = nil
                default: outcomes[k] = .failed(result?.error ?? "The engine gave no reason.")
                }
            } catch {
                run.record(row.name, status: "failed")
                outcomes[k] = .failed(ErrorText.plain(error))
            }
        }
        return run
    }

    /// Install what the user ticked in the review, one after another. Each is
    /// fetched, and goes in only when it is what the sheet showed; anything else
    /// is left out and shown again. A
    /// row that was changed here is among them only when the user took the new
    /// version for it.
    func installReviewed(_ rows: [LibraryRow], project: String?) async -> LibraryBulk {
        var run = LibraryBulk([])
        guard bulk == nil else { return run }
        defer { bulk = nil }
        for (i, row) in rows.enumerated() {
            bulk = (i, rows.count)
            do {
                let fetched = try await preview(row.id, project: project)
                guard LibraryReview.mayGo(row, fetched) else {
                    run.record(row.name, status: "moved")
                    await load(project: project)
                    continue
                }
                try await install(fetched, replaceMine: row.local != .clean, project: project)
                run.record(row.name, status: "updated")
            } catch {
                let moved = (error as? Refusal)?.asksForAnotherLook == true
                run.record(row.name, status: moved ? "moved" : "failed")
                if !moved { outcomes[key(row.id, project)] = .failed(ErrorText.plain(error)) }
                await load(project: project)
            }
        }
        return run
    }

    /// Takes a skill's folder to the Trash. The live check, which must not
    /// reach the user's own, sets another place.
    static var trash: (URL) throws -> Void = { try FileManager.default.trashItem(at: $0, resultingItemURL: nil) }

    /// What its source has no more. A plugin is an entry in a list the engine
    /// keeps; a skill is a folder.
    func remove(_ row: LibraryRow, folder: URL?, project: String?) async throws {
        busy.insert(row.id)
        defer { busy.remove(row.id) }
        if row.kind == "plugin" {
            try await act("remove", ["id": row.id], project: project)
        } else if let folder {
            try Self.trash(folder)
            await load(project: project)
        }
        outcomes[key(row.id, project)] = nil
    }

    func goBack(_ id: String, to kept: String, replaceMine: Bool, project: String?) async throws {
        busy.insert(id)
        defer { busy.remove(id) }
        try await act("back", ["id": id, "kept": kept, "replace": replaceMine], project: project)
        outcomes[key(id, project)] = nil
    }

    /// Record the proposed sources; nil means every proposal in the list.
    @discardableResult
    func confirmSources(_ ids: [String], project: String?) async throws -> Int {
        try await act("source", ["confirm": ids], project: project).recorded ?? 0
    }

    func setSource(_ id: String, url: String, project: String?) async throws {
        try await act("source", ["id": id, "url": url], project: project)
    }

    /// Look in a repository for what has no source. Matches become proposals.
    func compare(url: String, project: String?) async throws -> Int {
        try await act("source", ["compare": url], project: project, timeout: 180).found ?? 0
    }

    func set(_ id: String, auto: Bool? = nil, hold: Bool? = nil, skip: String? = nil, project: String?) async throws {
        var body: [String: Any] = ["id": id]
        if let auto { body["auto"] = auto }
        if let hold { body["hold"] = hold }
        if let skip { body["skip"] = skip }
        try await act("prefs", body, project: project)
    }

    func setLook(_ on: Bool) async throws {
        try await act("prefs", ["look": on], project: project)
    }

    // MARK: Transport

    /// An act, and the list as it is after it.
    @discardableResult
    private func act(_ path: String, _ body: [String: Any], project: String?, timeout: TimeInterval = 120) async throws -> Answer {
        let data = try await send(path, body, project: project, timeout: timeout)
        let answer = try JSONDecoder().decode(Answer.self, from: data)
        // Another project may have been opened meanwhile; its list stays.
        if let after = answer.state, project == self.project {
            lastRead += 1
            state = after
        }
        return answer
    }

    private func send(_ path: String, _ body: [String: Any], project: String?, timeout: TimeInterval) async throws -> Data {
        var body = body
        if let project { body["workDir"] = project }
        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/library/\(path)"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "x-marvin-client")
        req.timeoutInterval = timeout
        req.httpBody = try JSONSerialization.data(withJSONObject: body)
        let (data, response) = try await UserKey.send(req)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            struct Wire: Decodable { let error: String?; let code: String? }
            let said = try? JSONDecoder().decode(Wire.self, from: data)
            throw Refusal(code: said?.code ?? "", message: said?.error ?? "The engine answered with HTTP \(status).")
        }
        return data
    }
}
