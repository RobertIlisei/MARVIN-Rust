// LiveCheckDamage — the live check with files that are damaged, missing or not
// allowed to be read, and with projects and sessions that have lost something.
//
// The engine answers such a state with other values than a whole one. One value
// the app does not expect loses a whole screen, so the screens' own reads run
// in every such state. A refusal is no fault, as long as it says why.

import Foundation
import MARVINLogic

extension LiveCheck {
    func damaged(engine: String, claude: String) async {
        let files = FileManager.default
        let (data, kept) = (root.appendingPathComponent("data"), root.appendingPathComponent("kept"))
        let (own, ownKept) = (root.appendingPathComponent("work/.marvin"), root.appendingPathComponent("kept-project"))
        var round = 0
        /// The state after the checks before, with this done to it, and an engine that starts on it.
        @MainActor func again(_ change: () throws -> Void) async throws {
            round += 1
            // First, or it writes into the folder that is being put back.
            stop()
            for (now, was) in [(data, kept), (own, ownKept)] {
                if round == 1 { try files.copyItem(at: now, to: was) } else {
                    try files.moveItem(at: now, to: root.appendingPathComponent("\(now.lastPathComponent)-\(round)"))
                    try files.copyItem(at: was, to: now)
                }
            }
            try change()
            try await start(engine: engine, claude: claude)
        }

        await check("every screen reads its answer after the engine started again") {
            try await again {}
            try await screens(project, work, "one", mayRefuse: false)
        }
        await check("a session without a record") {
            try write("data/sessions/\(project)/bare.jsonl", #"{"type":"turn.user","at":"2026-01-02T10:00:00.000Z","message":"Made up"}"# + "\n")
            try await screens(project, work, "bare", mayRefuse: false)
            try await screens(project, work, "nobody", mayRefuse: false)
        }
        await check("a damaged line or record costs only itself") {
            let (chat, list) = ("data/sessions/\(project)/one.jsonl", "data/projects.json")
            let whole = try some(try await ChatService.shared.fetchSession(projectId: project, sessionId: "one"), "the session")
            try write(chat, read(chat) + #"{"type":"turn.user","at":"2026-01-02T10:00:00.000Z","message":7}"# + "\n")
            let now = try some(try await ChatService.shared.fetchSession(projectId: project, sessionId: "one"), "the session with a damaged line")
            try need(now.turns.count == whole.turns.count && now.unreadable == 1, "\(now.turns.count) of \(whole.turns.count) lines, \(now.unreadable) not read")
            guard var file = try JSONSerialization.jsonObject(with: Data(read(list).utf8)) as? [String: Any], let rows = file["projects"] as? [Any] else { throw Wrong("the list") }
            file["projects"] = rows + [["workDir": "/made/up"], ["id": 4, "name": 5, "workDir": "/made/up/too"]]
            try write(list, String(decoding: JSONSerialization.data(withJSONObject: file), as: UTF8.self))
            try write("data/active-project.json", #"{"id":7}"#)
            let projects = try await ProjectsService.shared.list()
            try need(projects.projects.contains { $0.id == project } && projects.active == nil, "\(projects)")
        }
        await check("an empty project") {
            let folder = root.appendingPathComponent("empty").path
            try files.createDirectory(atPath: folder, withIntermediateDirectories: true)
            try await ProjectsService.shared.addProject(workDir: folder, name: "Empty")
            try await screens(try await id(of: "Empty"), folder, "none", mayRefuse: false)
        }
        await check("a project whose folder is gone") {
            let folder = root.appendingPathComponent("gone").path
            try files.createDirectory(atPath: folder, withIntermediateDirectories: true)
            try await ProjectsService.shared.addProject(workDir: folder, name: "Gone")
            let gone = try await id(of: "Gone")
            try files.moveItem(atPath: folder, toPath: folder + "-away")
            try await screens(gone, folder, "none", mayRefuse: true)
        }
        await check("a folder the engine does not take, with its reason") {
            do {
                try await ProjectsService.shared.addProject(workDir: root.appendingPathComponent("never").path)
            } catch {
                return try need(ErrorText.plain(error) == "Path does not exist.", ErrorText.plain(error))
            }
            throw Wrong("it was taken")
        }
        await check("one damaged value at a time") {
            try await again {}
            var told: [String] = []
            let (mine, tab) = ("data/sessions/\(project)/", "data/supervisor/\(project)/")
            // The files whose records the engine hands on as they are.
            let whose: [(String, Part)] = [
                (mine + "one.jsonl", .sessions), (mine + "one.meta.json", .sessions), (mine + ".summaries.json", .sessions),
                ("data/practice/rules.json", .practice), ("data/practice/\(project)/ledger.json", .practice),
                (tab + "messages.jsonl", .chat), ("work/.marvin/worktrees.json", .trees), ("data/cost-tracker.json", .costs),
            ]
            for (name, part) in whose {
                let text = read(name)
                let json = { (text: String) in try? JSONSerialization.jsonObject(with: Data(text.utf8), options: .fragmentsAllowed) }
                let records = json(text).map { [$0] } ?? text.split(separator: "\n").compactMap { json(String($0)) }
                var paths = Set<[String]>()
                for record in records { Self.leaves(record, [], &paths) }
                try need(!paths.isEmpty, "nothing in \(name)")
                // Without a readable tree the record counts as none: a guess could send a click to the wrong files.
                for path in paths.sorted(by: { $0.joined() < $1.joined() }) where !(name.hasSuffix("meta.json") && path.first == "tree") {
                    for (kind, change) in Self.single {
                        let out = try records.map { try JSONSerialization.data(withJSONObject: Self.at(path[...], $0, change) ?? NSNull(), options: .fragmentsAllowed) }
                        try write(name, out.map { String(decoding: $0, as: UTF8.self) }.joined(separator: "\n") + "\n")
                        do { try await screens(project, work, "one", mayRefuse: true, of: part) } catch {
                            told.append("\(name) \(path.joined(separator: ".")) \(kind): \((error as? Wrong)?.errorDescription ?? "\(error)")")
                        }
                    }
                }
                try write(name, text)
            }
            try need(told.isEmpty, "\(told.count) values lose a screen:\n" + told.joined(separator: "\n"))
        }
        await check("the rules file may not be read") {
            try await again { try files.setAttributes([.posixPermissions: 0], ofItemAtPath: data.appendingPathComponent("practice/rules.json").path) }
            let view = try await PracticeService.shared.load(projectId: project)
            try need(view.rulesUnreadable != nil, "the pane does not hear of it: \(view)")
        }
        for (name, text) in Self.shapes {
            await check("damaged files: \(name)") {
                try await again { 
                    for file in try stored(in: data) + stored(in: own) + never(data, own) {
                        // For a transcript it may not read the engine answers 500 without a word.
                        if text == nil, file.path.contains("/sessions/"), file.pathExtension == "jsonl" { continue }
                        try damage(file, text)
                    }
                }
                try await screens(project, work, "one", mayRefuse: true)
            }
            await check("a damaged project list: \(name)") {
                try await again { try damage(data.appendingPathComponent("projects.json"), text) }
                try await screens(project, work, "one", mayRefuse: true)
            }
        }
        for (name, change) in Self.changes {
            await check("values of another kind: \(name)") {
                try await again {
                    for file in try stored(in: data) + stored(in: own) {
                        let lines = try String(contentsOf: file, encoding: .utf8).split(separator: "\n", omittingEmptySubsequences: true)
                        let out = lines.map { line -> String in
                            guard let json = try? JSONSerialization.jsonObject(with: Data(line.utf8), options: .fragmentsAllowed),
                                  let data = try? JSONSerialization.data(withJSONObject: Self.changed(json, change), options: .fragmentsAllowed) else { return String(line) }
                            return String(decoding: data, as: UTF8.self)
                        }
                        try damage(file, out.joined(separator: "\n") + "\n")
                    }
                }
                try await screens(project, work, "one", mayRefuse: true)
            }
        }
    }

    // MARK: - Damage

    /// As the engine's own test of damaged files has them (`rust/app/tests/routes/damaged.rs`), and a file nobody may read.
    private static let shapes: [(String, String?)] = {
        let keys = ["projects", "projectId", "entries", "jobs", "wakeups", "messages", "rules", "items", "worktrees", "version", "tree",
                    "posture", "roles", "efforts", "queue", "holds", "mode", "autonomy", "intervals", "files", "enabled", "claudeRateLimits",
                    "findings", "runs", "watermarks", "plans", "sessions", "default", "days", "lifetime", "branches", "templates"]
        let all = { (value: String) in "{" + keys.map { "\"\($0)\":\(value)" }.joined(separator: ",") + "}" }
        return [("not to be read", nil), ("empty", ""), ("cut off", "{cut"), ("a list", #"[1,null,"a",{}]"#), ("nothing", "null"),
                ("numbers", all("7")), ("objects", all(#"{"a":null,"b":1}"#)),
                ("odd lists", all(#"[null,7,"a",[],{},{"id":4,"workDir":5,"at":6,"v":2,"type":9}]"#)), ("texts", all(#""half""#))]
    }()

    /// What an older or a foreign file does to single values.
    private static let changes: [(String, @Sendable (Any) -> Any?)] = [
        ("texts are numbers", { $0 is String ? 7 : $0 }), ("texts are missing", { $0 is String ? nil : $0 }),
        ("numbers are texts", { $0 is NSNumber ? "7" : $0 }), ("numbers are missing", { $0 is NSNumber ? nil : $0 }),
        ("numbers are fractions", { v in (v as? NSNumber).map { CFGetTypeID($0) == CFBooleanGetTypeID() ? $0 : $0.doubleValue + 0.5 as NSNumber } ?? v }),
    ]

    private static let single: [(String, (Any) -> Any?)] = [
        ("missing", { _ in nil }),
        ("other", { v in v is String ? 7 : (v as? NSNumber).map { CFGetTypeID($0) == CFBooleanGetTypeID() } == true ? "half" : v is NSNumber ? "7" : 7 }),
    ]
    private static func leaves(_ json: Any, _ path: [String], _ out: inout Set<[String]>) {
        if let map = json as? [String: Any], !map.isEmpty { for (key, value) in map { leaves(value, path + [key], &out) } }
        else if let list = json as? [Any], !list.isEmpty { for value in list { leaves(value, path + ["*"], &out) } }
        else if !path.isEmpty { out.insert(path) }
        if path.count > 1 || (path.count == 1 && !out.contains(path)) { out.insert(path) }
    }
    private static func at(_ path: ArraySlice<String>, _ json: Any, _ change: (Any) -> Any?) -> Any? {
        guard let key = path.first else { return change(json) }
        if key == "*", let list = json as? [Any] { return list.compactMap { at(path.dropFirst(), $0, change) } }
        if var map = json as? [String: Any], let value = map[key] {
            map[key] = at(path.dropFirst(), value, change)
            return map
        }
        return json
    }

    private static func changed(_ json: Any, _ change: (Any) -> Any?) -> Any {
        if let map = json as? [String: Any] {
            return map.reduce(into: [String: Any]()) { out, one in
                let whole = one.value is [String: Any] || one.value is [Any]
                // What a line is stays, or the engine passes over all of it.
                out[one.key] = whole ? changed(one.value, change) : one.key == "type" ? one.value : change(one.value)
            }
        }
        if let list = json as? [Any] {
            return list.compactMap { $0 is [String: Any] || $0 is [Any] ? changed($0, change) : change($0) }
        }
        return json
    }

    private func damage(_ file: URL, _ text: String?) throws {
        if let text { try Data(text.utf8).write(to: file) } else {
            if !FileManager.default.fileExists(atPath: file.path) { try Data().write(to: file) }
            try FileManager.default.setAttributes([.posixPermissions: 0], ofItemAtPath: file.path)
        }
    }

    /// What the checks before left, without the project list, which decides on every answer.
    private func stored(in folder: URL) throws -> [URL] {
        let names = try FileManager.default.subpathsOfDirectory(atPath: folder.path)
        return names.filter { name in
            // Damaged settings of the practice loop come back as they are; the engine has to take its own instead.
            [".json", ".jsonl", ".idx"].contains { name.hasSuffix($0) } && !["projects.json", "practice/config.json"].contains(name)
                && !["code-nav/", "core-skills/", "library/skills", "worktrees/"].contains { name.hasPrefix($0) }
        }.map { folder.appendingPathComponent($0) }
    }

    /// Files the checks before did not need.
    private func never(_ data: URL, _ own: URL) -> [URL] {
        ["role-models.json", "plugin-sources.json", "honeycomb.json", "sandbox.json", "machine.json", "reminders.json"].map { data.appendingPathComponent($0) }
            + ["queue", "merge", "places", "starts", "pulls", "pull-policy", "templates", "stop", "opened-tabs"].map { data.appendingPathComponent("supervisor/\(project)/\($0).json") }
            + ["follows"].map { data.appendingPathComponent("supervisor/\(project)/\($0).jsonl") }
            + [own.appendingPathComponent("skills.json"), own.appendingPathComponent("memory.md")]
    }

    // MARK: - The reads

    private struct Part: OptionSet {
        let rawValue: Int
        static let app = Part(rawValue: 1), project = Part(rawValue: 2), sessions = Part(rawValue: 4), practice = Part(rawValue: 8), supervisor = Part(rawValue: 16)
        static let chat = Part(rawValue: 32), trees = Part(rawValue: 64), costs = Part(rawValue: 128)
        static let all = Part(rawValue: 255)
    }

    private func id(of name: String) async throws -> String {
        try await until("the project \(name)") { ProjectsService.shared.projects.contains { $0.name == name } }
        return ProjectsService.shared.projects.first { $0.name == name }!.id
    }

    /// The answer of an address, for what the app reads without a word when it fails.
    private func answer(_ path: String, _ query: [String: String]) async throws -> Data {
        var parts = URLComponents(url: ServerConfig.baseURL.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        parts.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) }
        var request = URLRequest(url: parts.url!)
        request.setValue("1", forHTTPHeaderField: "x-marvin-client")
        let (data, response) = try await UserKey.send(request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status != 200, path.hasPrefix("api/files") { throw FilesServiceError.httpStatus(status, body: String(decoding: data, as: UTF8.self)) }
        if status != 200 { throw ChatServiceError.httpStatus(status, body: String(decoding: data, as: UTF8.self)) }
        return data
    }

    /// Everything the screens of one project read, with what they read it into.
    private func screens(_ project: String, _ work: String, _ session: String, mayRefuse: Bool, of part: Part = .all) async throws {
        let (files, supervisor) = (FilesService.shared, SupervisorService.shared)
        var bad: [String] = []
        @MainActor func one(_ what: String, _ body: () async throws -> Void) async {
            do { try await body() } catch {
                let lost: Bool
                switch error {
                case is DecodingError, is Wrong, FilesServiceError.decode: lost = true
                case SupervisorServiceError.transport: lost = true
                default: lost = false
                }
                let said = ErrorText.plain(error)
                if lost || !mayRefuse || said == ErrorText.fallback || said.contains("HTTP ") {
                    bad.append("\(what): \(lost ? "NOT READ " : "")\(said) | \(String(describing: error).prefix(500))")
                } else if part == .all { print("      refused  \(what): \(said)") }
            }
        }
        @MainActor func raw<T>(_ what: String, _ path: String, _ query: [String: String], _ read: (Data) throws -> T?) async {
            await one(what) {
                let data = try await answer(path, query)
                try need(try read(data) != nil, "the answer: \(String(decoding: data.prefix(700), as: UTF8.self))")
            }
        }
        @MainActor func page<T: SupervisorReadable>(_ route: SupervisorRoute, _ type: T.Type) async {
            await one("supervisor/\(route.rawValue)") {
                let data = try await supervisor.read(route, projectId: project)
                try need(T.read(data) != nil, "the answer: \(String(decoding: data.prefix(700), as: UTF8.self))")
            }
        }
        func json<T: Decodable>(_ type: T.Type) -> (Data) throws -> T? { { try JSONDecoder().decode(type, from: $0) } }

        if part.contains(.app) {
        await one("projects") { _ = try await ProjectsService.shared.list() }
        await raw("health", "api/health", [:], json(SidecarHealth.self))
        await raw("sign-in", "api/auth/config", [:], json(AuthConfigStatus.self))
        await raw("roles", "api/models/roles", [:], json(ModelsDialog.HelperRolesWire.self))
        await one("models") { _ = try await supervisor.modelEntries() }

        }
        if part.contains(.project) {
        await one("files") { _ = try await files.fetchTree(cwd: work) }
        await one("marks") { _ = try await files.fetchStatus(cwd: work) }
        await one("git") { _ = try await files.fetchGitStatus(cwd: work) }
        await one("branches") { _ = try await files.fetchBranches(cwd: work) }
        await one("history") { _ = try await files.fetchGraph(cwd: work) }
        await one("stashes") { _ = try await files.fetchStashes(cwd: work) }
        await one("checkouts") { _ = try await files.fetchRepos(cwd: work) }
        await one("a merge that runs") { _ = try await files.fetchIntegrationJob(cwd: work) }
        await raw("search", "api/files/search", ["cwd": work, "q": "greeting"], json(SearchAPIResponse.self))

        struct Counts: Decodable { let counts: BacklogStatusCounts }
        await one("backlog") { _ = try await BacklogService.shared.fetch(workDir: work) }
        await one("backlog, closed") { _ = try await BacklogService.shared.fetchResolved(workDir: work, offset: 0) }
        await raw("backlog, counts", "api/backlog/counts", ["workDir": work], json(Counts.self))
        await raw("skills", "api/skills", ["workDir": work], json(SkillsIndexResponse.self))
        await raw("plugins", "api/plugins", ["workDir": work], json(PluginsResponse.self))
        struct Commands: Decodable { let commands: [SlashCommand] }
        await raw("commands", "api/commands", ["projectId": project, "workDir": work], json(Commands.self))
        await raw("updates", "api/library/updates", ["workDir": work], json(LibraryState.self))
        await one("what a turn starts with") { _ = try await ContextService.shared.fetch(workDir: work, model: nil, personality: nil) }

        }
        if part.contains(.trees) { await one("worktrees") { _ = try await files.fetchWorktrees(cwd: work) } }
        if part.contains(.costs) { await raw("costs", "api/cost", ["projectId": project]) { try CostService.decode($0) } }
        if part.contains(.chat) { await one("supervisor, chat") { _ = try await supervisor.conversation(projectId: project) } }
        if part.contains(.sessions) {
        struct Wakeups: Decodable { let wakeups: [ActivityPopover.WakeupSummary] }
        struct Jobs: Decodable { let jobs: [ActivityPopover.JobSummary] }
        struct Entries: Decodable { let entries: [ActivityPopover.AuditEntry] }
        await raw("wakeups", "api/wakeups", ["projectId": project], json(Wakeups.self))
        await raw("jobs", "api/background-jobs", ["sessionId": session], json(Jobs.self))
        await raw("what ran by itself", "api/audit/auto", ["cwd": work, "limit": "20"], json(Entries.self))
        await raw("what a stop would end", "api/session/stop-all", ["marvinSessionId": session, "projectId": project], json(SessionStopService.Scope.self))

        await one("sessions") { _ = try await ChatService.shared.fetchSessions(projectId: project) }
        await one("a session") { _ = try await ChatService.shared.fetchSession(projectId: project, sessionId: session, tail: 40) }
        await raw("the rows of the sessions", "api/sessions/watch", ["projectId": project, "ids": session]) { SessionWatchRowWire.decodeSnapshot($0) }
        struct Meta: Decodable { let meta: SessionMetaService.MetaWire? }
        await raw("the record of a session", "api/sessions/meta", ["projectId": project, "sessionId": session], json(Meta.self))
        await raw("the plan of a session", "api/sessions/plans", ["projectId": project, "sessionId": session]) { SupervisorJSON.parse($0) }  // a plan that cannot be read is taken from the transcript
        await raw("the changes of a session", "api/changes", ["cwd": work, "marvinSessionId": session], json(AgentChangesList.self))

        }
        if part.contains(.practice) {
        await one("practice") { _ = try await PracticeService.shared.load(projectId: project) }
        }
        if part.contains(.supervisor) {
        await one("supervisor") { _ = try await supervisor.status(projectId: project) }
        await one("supervisor, cards") { _ = try await supervisor.inbox(projectId: project, state: "all") }
        await one("supervisor, log") { _ = try await supervisor.ledger(projectId: project) }
        await one("supervisor, follows") { _ = try await supervisor.follows(projectId: project) }
        await one("supervisor, queue") { _ = try await supervisor.queue(projectId: project) }
        await one("supervisor, merge") { _ = try await supervisor.merge(projectId: project) }
        await one("supervisor, check") { _ = try await supervisor.lastAudit(projectId: project) }
        await one("notices") { _ = try await supervisor.notices(projectId: project) }
        await page(.mandates, SupervisorMandates.self)
        await page(.grants, SupervisorGrants.self)
        await page(.commands, SupervisorCommands.self)
        await page(.pull, SupervisorPull.self)
        await page(.templates, SupervisorTemplates.self)
        await page(.notes, SupervisorNotes.self)
        await page(.machine, SupervisorMachine.self)
        await page(.reminders, SupervisorReminders.self)
        await page(.web, SupervisorWeb.self)
        await page(.report, SupervisorReport.self)
        await one("supervisor/decided") {
            try need(SupervisorDecision.readAll(try await supervisor.read(.decided, projectId: project)) != nil, "the decisions")
        }
        }
        try need(bad.isEmpty, "\(bad.count) not shown:\n        " + bad.joined(separator: "\n        "))
    }
}
