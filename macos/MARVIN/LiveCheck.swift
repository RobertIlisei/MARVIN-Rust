// LiveCheck — the app's own requests against a real engine, without a window.
//
// `scripts/live-check.sh` builds the engine and the stand-in for `claude`, makes
// an empty folder and starts this app with `MARVIN_LIVE_CHECK=<folder>`. The
// check starts the engine there as the app starts it, with a key of its own,
// calls it through the app's services and says what the app could not read.
// Nothing here is reached without that variable.

import AppKit
import Darwin
import Foundation
import MARVINLogic

@MainActor
final class LiveCheck {
    /// Runs the check and ends the app, before a window exists.
    static func runIfRequested() {
        guard let folder = ProcessInfo.processInfo.environment["MARVIN_LIVE_CHECK"], !folder.isEmpty else { return }
        let root = URL(fileURLWithPath: folder, isDirectory: true)
        let env = ProcessInfo.processInfo.environment
        let inside = { (path: String?) in
            guard let path, let real = realpath(path, nil), let whole = realpath(folder, nil) else { return false }
            defer { free(real); free(whole) }
            return String(cString: real).hasPrefix(String(cString: whole) + "/")
        }
        guard ![3030, 3130].contains(ServerConfig.port),
              inside(FileManager.default.homeDirectoryForCurrentUser.path), inside(env["MARVIN_DATA_DIR"]),
              let engine = env["MARVIN_LIVE_ENGINE"], let claude = env["MARVIN_LIVE_CLAUDE"] else {
            print("live check: start it with scripts/live-check.sh; it never runs on the ports or in the folders of an installed MARVIN. Home: \(FileManager.default.homeDirectoryForCurrentUser.path), port \(ServerConfig.port).")
            exit(2)
        }
        if let complaint = BuiltForSDK.complaint {
            print("live check: \(complaint)")
            exit(2)
        }
        // The services ask whether the app is in front. It never is.
        NSApplication.shared.setActivationPolicy(.prohibited)
        let check = LiveCheck(root: root)
        CheckWindows.keepOffDisplays { if check.engine.isRunning { check.engine.terminate() } }
        var done = false
        Task { await check.run(engine: engine, claude: claude); done = true }
        let limit = part == nil ? 240.0 : 900 + (Double(env["MARVIN_LIVE_SECONDS"] ?? "") ?? 600) * 2.5
        let deadline = Date().addingTimeInterval(limit)
        while !done, Date() < deadline { RunLoop.main.run(until: Date().addingTimeInterval(0.02)) }
        if !done { check.failures.append("not finished after \(Int(limit)) seconds, at: \(check.now)") }
        check.end()
    }

    struct Wrong: LocalizedError {
        let errorDescription: String?
        init(_ why: String) { errorDescription = why }
    }

    /// One part alone, by its script: "source-control" (LiveCheckSourceControl.swift). Nil: everything else.
    static let part = ProcessInfo.processInfo.environment["MARVIN_LIVE_PART"]

    let root: URL
    private(set) var engine = Process()
    private let began = Date()
    private var now = "start"
    private var count = 0
    private var failures: [String] = []
    /// The project's id, as the engine gave it.
    var project = ""
    var work: String { root.appendingPathComponent("work").path }

    private init(root: URL) { self.root = root }

    // MARK: - Running

    func check(_ what: String, _ body: () async throws -> Void) async {
        now = what
        count += 1
        do { try await body(); print("ok    \(what)") } catch {
            // The app's sentence, and what a developer needs beside it.
            print("FAIL  \(what)\n      \(ErrorText.plain(error))\n      \(String(describing: error).prefix(900))")
            failures.append(what)
        }
        fflush(stdout)
    }

    func need(_ is: Bool, _ what: @autoclosure () -> String) throws { if !`is` { throw Wrong(what()) } }
    func some<T>(_ value: T?, _ what: String) throws -> T {
        guard let value else { throw Wrong("nothing readable: \(what)") }
        return value
    }

    func until(_ what: String, _ done: () async throws -> Bool) async throws {
        let deadline = Date().addingTimeInterval(30)
        while try await !done() {
            try need(Date() < deadline, "never came: \(what)")
            try await Task.sleep(for: .milliseconds(100))
        }
    }

    /// The engine of this check, and only that one.
    func stop() {
        guard engine.isRunning else { return }
        engine.terminate()
        let deadline = Date().addingTimeInterval(10)
        while engine.isRunning, Date() < deadline { usleep(50_000) }
        if engine.isRunning { failures.append("the engine does not end when it is asked to") }
    }

    /// Ends the engine, whatever happened, and then the app. Should the app not
    /// come this far, the engine ends by itself: it watches who started it.
    private func end() -> Never {
        stop()
        let took = String(format: "%.1f s", Date().timeIntervalSince(began))
        print(failures.isEmpty ? "live check: \(count) checks passed in \(took)"
              : "live check: \(failures.count) of \(count) failed in \(took)\n  \(failures.joined(separator: "\n  "))")
        exit(failures.isEmpty ? 0 : 1)
    }

    func start(engine path: String, claude: String) async throws {
        let env = ProcessInfo.processInfo.environment
        stop()
        engine = Process()
        try script([])
        engine.executableURL = URL(fileURLWithPath: path)
        engine.currentDirectoryURL = root
        engine.environment = [
            "PATH": env["PATH"] ?? "/usr/bin:/bin", "HOME": env["HOME"] ?? "", "TMPDIR": root.path,
            "MARVIN_DATA_DIR": env["MARVIN_DATA_DIR"] ?? "",
            // As the app starts it (`RustEngine.environment`), on a test's port.
            "MARVIN_RUST_REPLACES": "1", "MARVIN_RUST_APP": "1", "MARVIN_RUST_TURNS": "rust", "MARVIN_RUST_ALLOW_TURNS": "1",
            "MARVIN_PORT": String(ServerConfig.port), "MARVIN_RUST_TEST_PORT": String(ServerConfig.port),
            // No login, no network, and nothing but the stand-in.
            "MARVIN_RUST_CLAUDE": claude, "MARVIN_TEST_STANDINS_ONLY": "1",
            "MARVIN_USE_HOST_CREDENTIALS": "0", "ANTHROPIC_API_KEY": "sk-ant-test-not-a-key",
            "HTTPS_PROXY": "http://127.0.0.1:9", "HTTP_PROXY": "http://127.0.0.1:9", "MARVIN_WORKTREE_MIN_FREE_GB": "1",
            "FAKE_CLAUDE_SCRIPT": root.appendingPathComponent("script.json").path,
            "FAKE_CLAUDE_LOG": root.appendingPathComponent("log").path, "FAKE_CLAUDE_ROOT": root.path,
        ]
        if Self.part != nil {
            // Beside the installed MARVIN and never in its place.
            engine.environment?["MARVIN_RUST_REPLACES"] = nil
            engine.environment?["MARVIN_RUST_TEST_PORT"] = nil
            engine.environment?["MARVIN_DATA_DIR"] = nil
            engine.environment?["MARVIN_RUST_DATA_DIR"] = env["MARVIN_DATA_DIR"]
        }
        let log = root.appendingPathComponent("engine.log")
        FileManager.default.createFile(atPath: log.path, contents: nil)
        let out = try FileHandle(forWritingTo: log)
        engine.standardOutput = out
        engine.standardError = out
        UserKey.shared.handOver(to: engine)
        try engine.run()
        let health = HealthMonitor()
        try await until("the engine's first answer; it said: \(read("engine.log").suffix(600))") {
            try need(engine.isRunning, "the engine ended: \(read("engine.log").suffix(600))")
            await health.refreshNow()
            return health.state.isOnline
        }
    }

    // MARK: - Tools

    func read(_ file: String) -> String {
        (try? String(contentsOf: root.appendingPathComponent(file), encoding: .utf8)) ?? ""
    }
    func write(_ file: String, _ text: String) throws {
        let url = root.appendingPathComponent(file)
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try text.write(to: url, atomically: true, encoding: .utf8)
    }
    /// What the stand-in plays, read at each of its starts (`rust/bench/README.md`).
    private func script(_ more: [[String: Any]]) throws {
        // Said with how much was read for it, as the program does.
        let say: (String) -> [[String: Any]] = {
            [["emit": ["type": "assistant", "parent_tool_use_id": NSNull(), "message": [
                "role": "assistant", "content": [["type": "text", "text": $0]], "usage": ["input_tokens": 9000, "cache_read_input_tokens": 491_000]] as [String: Any]] as [String: Any]],
             ["result": [String: Any]()]]
        }
        let write: [String: Any] = ["tool": "Write", "id": "w1", "input": ["file_path": "$CWD/notes.md", "content": "made up\n"]]
        // The last one that fits is played.
        let all: [[String: Any]] = [
            ["name": "talk", "match": "", "steps": say("Hello.")],
            ["name": "card", "match": "write the notes", "steps": [write] + say("Handled.")],
            ["name": "wait", "match": "wait for me", "steps": [["say": "Waiting."], ["mark": "waiting"], ["wait_user": true]] + say("Went on.")],
            ["name": "fails", "match": "break it", "steps": [["result": ["is_error": true, "subtype": "error_during_execution", "result": "made-up failure"]]]],
        ] + Self.paced(write) + more
        try self.write("script.json", String(decoding: try JSONSerialization.data(withJSONObject: ["scripts": all]), as: UTF8.self))
    }

    func git(_ arguments: String..., in folder: String? = nil) throws {
        let git = Process()
        git.executableURL = URL(fileURLWithPath: "/usr/bin/git")
        git.arguments = ["-C", folder ?? work, "-c", "user.name=Test", "-c", "user.email=test@example.com"] + arguments
        git.standardOutput = FileHandle.nullDevice
        try git.run()
        git.waitUntilExit()
        try need(git.terminationStatus == 0, "git \(arguments.joined(separator: " ")) ended with \(git.terminationStatus)")
    }

    /// For what a view reads itself: the same address, and the view's own type.
    func get<T: Decodable>(_ type: T.Type, _ path: String, _ query: [String: String] = [:]) async throws -> T {
        var parts = URLComponents(url: ServerConfig.baseURL.appendingPathComponent(path), resolvingAgainstBaseURL: false)!
        if !query.isEmpty { parts.queryItems = query.map { URLQueryItem(name: $0.key, value: $0.value) } }
        var request = URLRequest(url: parts.url!)
        request.setValue("1", forHTTPHeaderField: "x-marvin-client")
        let (data, response) = try await URLSession.shared.data(for: request)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        try need(status == 200, "\(path) answered \(status): \(String(decoding: data.prefix(300), as: UTF8.self))")
        do { return try JSONDecoder().decode(type, from: data) } catch {
            throw Wrong("\(path): \(error)\n      the answer: \(String(decoding: data.prefix(1500), as: UTF8.self))")
        }
    }

    struct Ran {
        var started: TurnStarted?
        var cards: [ConfirmRequest] = []
        var completed: TurnCompleted?
        var error: TurnError?
        var messages: [ChatMessage] = []
        var notices: [String] = []
        /// Answers that no type of the app's stands for.
        var unknown: [String] = []
    }

    func turn(_ session: String, _ message: String, tree: String = "shared", strategy: String = "auto",
                      onStart: (TurnStarted) async throws -> Void = { _ in },
                      onCard: (ConfirmRequest) async throws -> Void = { _ in }) async throws -> Ran {
        let request = ChatRequest(message: message, cwd: work, projectId: project, marvinSessionId: session,
                                  permissionStrategy: strategy, tree: tree, sessionTitle: message)
        var ran = Ran()
        for try await event in ChatService.shared.streamTurn(request: request) {
            switch event {
            case .turnStarted(let s): ran.started = s; try await onStart(s)
            case .cliEvent(let data):
                ChatStreamReducer.apply(to: &ran.messages, cliEventData: data)
                if let text = SystemNotice.text(cliEventData: data) { ran.notices.append(text) }
            case .confirmRequest(let card): ran.cards.append(card); try await onCard(card)
            case .turnCompleted(let c): ran.completed = c
            case .turnError(let e): ran.error = e
            case .unknown(let name, _): ran.unknown.append(name)
            }
        }
        return ran
    }

    private func card(_ what: String, _ wanted: (SupervisorInboxItem) -> Bool) async throws -> SupervisorInboxItem {
        var found: SupervisorInboxItem?
        try await until(what) {
            found = try await SupervisorService.shared.inbox(projectId: project).first(where: wanted)
            return found != nil
        }
        return found!
    }

    // MARK: - The checks

    private func run(engine: String, claude: String) async {
        await check("the engine starts with the app's key") { try await start(engine: engine, claude: claude) }
        guard failures.isEmpty else { return }
        if Self.part == "source-control" { return await sourceControl(engine: engine, claude: claude) }
        await lists()
        await turns()
        await pace()
        await cards()
        await mandates()
        await rules()
        await pages()
        await library()
        await paused()
        await usersOnly()
        await key()
        await damaged(engine: engine, claude: claude)
    }

    /// 1. What the app reads at its start and for each pane.
    private func lists() async {
        await check("a project is added and is the active one") {
            struct Wire: Decodable { struct One: Decodable { let id, name, workDir: String }; let projects: [One]; let active: String? }
            let empty = try await get(Wire.self, "api/projects")
            try need(empty.projects.isEmpty, "a new data folder has projects")
            try git("init", "-q", "-b", "main")
            try write("work/readme.md", "# Made up\n")
            try write("work/src/greeting.swift", "let greeting = \"hello\"\n")
            try write("work/.gitignore", ".marvin/\n")
            try write("work/.marvin/skills/headless/SKILL.md", "No header.\n")
            try write("home/.claude/skills/bare/SKILL.md", "Bare text without a header.\n")
            var plugins: [String: Any] = [:]
            for (name, manifest) in [("parted", #"{"name":"parted"}"#), ("refused", "[]")] {
                try write("home/.claude/plugins/cache/\(name)/.claude-plugin/plugin.json", manifest)
                try write("home/.claude/plugins/cache/\(name)/bin/tool", "made up\n")
                plugins["\(name)@made-up"] = [["scope": "user", "version": "1", "installPath": root.appendingPathComponent("home/.claude/plugins/cache/\(name)").path]]
            }
            try write("home/.claude/plugins/installed_plugins.json",
                      String(decoding: JSONSerialization.data(withJSONObject: ["version": 2, "plugins": plugins] as [String: Any]), as: UTF8.self))
            try git("add", "-A")
            try git("commit", "-qm", "first")
            try await ProjectsService.shared.addProject(workDir: work, name: "Sample")
            let all = try await get(Wire.self, "api/projects")
            let one = try some(all.projects.first, "the project")
            project = one.id
            try need(one.name == "Sample" && all.active == one.id, "\(all)")
            try await until("the app's own list") { ProjectsService.shared.activeProjectId == one.id }
        }
        guard !project.isEmpty else { return }
        await check("health, sign-in, models and roles") {
            let health = try await get(SidecarHealth.self, "api/health")
            try need(health.ok && health.dataDir != nil && health.model != nil && health.auth?.mode != nil, "\(health)")
            try need(health.claudeNeeded == false && ClaudeCode.inUse(version: health.claudeVersion, path: health.claudeBinary) != nil, "\(health)")
            _ = try await get(AuthConfigStatus.self, "api/auth/config")
            try need(try await !SupervisorService.shared.modelEntries().isEmpty, "no models")
            await ModelList.shared.load()
            let roles = try await get(ModelsDialog.HelperRolesWire.self, "api/models/roles").roles
            try need(roles.contains { $0.role == "supervisor" }, "roles: \(roles.map(\.role))")
        }
        await check("files, search and git") {
            let files = FilesService.shared
            try need(try await files.fetchTree(cwd: work).count >= 2, "the tree is empty")
            try need(try await files.fetchContent(cwd: work, path: "readme.md").content == "# Made up\n", "the content differs")
            try write("work/readme.md", "# Made up\n\nChanged.\n")
            let marks = try await files.fetchStatus(cwd: work)
            try need(marks.status[work + "/readme.md"] != nil, "the change has no mark: \(marks)")
            let status = try await files.fetchGitStatus(cwd: work)
            try need(status.branch?.name == "main" && status.files?.first?.path == "readme.md", "\(status)")
            try need(try await files.fetchDiff(cwd: work, path: "readme.md").diff.contains("+Changed."), "the diff lacks the change")
            try need(try await files.fetchBranches(cwd: work).locals?.first?.isCurrent == true, "no current branch")
            try need(try await files.fetchGraph(cwd: work).commits?.first?.subject == "first", "the graph lacks the commit")
            try need(try await files.fetchStashes(cwd: work).enabled, "stashes are off")
            try need(try await files.fetchRepos(cwd: work).repos?.count == 1, "not one checkout")
            try need(try await files.fetchWorktrees(cwd: work).worktrees?.isEmpty == true, "worktrees in a new project")
            _ = try await files.fetchIntegrationJob(cwd: work)
            let found = try await get(SearchAPIResponse.self, "api/files/search", ["cwd": work, "q": "greeting"])
            try need(found.results.first?.file.hasSuffix("greeting.swift") == true, "\(found)")
            try git("checkout", "-q", "readme.md")
        }
        await check("backlog: add, list, counts") {
            let backlog = BacklogService.shared
            _ = try await backlog.add(workDir: work, title: "Tidy the greeting", body: "Made up.", severity: "low")
            let item = try some(try await backlog.fetch(workDir: work).first, "the item")
            try need(item.title == "Tidy the greeting" && item.severity == "low", "\(item)")
            try await backlog.setStatus(workDir: work, id: item.id, status: "done")
            try need(try await backlog.fetchResolved(workDir: work, offset: 0).items.first?.id == item.id, "it is not among the closed ones")
            let counts = try some(await backlog.counts(workDir: work), "the counts")
            try need(counts.done == 1, "\(counts)")
        }
        await check("skills, plugins, commands and updates") {
            let skills = try await get(SkillsIndexResponse.self, "api/skills", ["workDir": work])
            try need(skills.projectLocal.first?.loadIssue?.blocked == true, "the project's broken skill has no reason")
            let mine = try some(skills.userGlobal.first { $0.name == "bare" }?.loadIssue, "why the user's skill is hard to choose")
            try need(!mine.blocked && !mine.reason.isEmpty, "\(mine)")
            let plugins = try await get(PluginsResponse.self, "api/plugins", ["workDir": work]).plugins
            func leftOut(_ name: String) -> PluginLeftOut { PluginLeftOut(plugins.first { $0.name == name }?.leftOut) }
            try need(leftOut("parted").parts?.contains("bin") == true && leftOut("parted").whole == nil, "\(plugins)")
            try need(leftOut("refused").whole?.reason.isEmpty == false, "the refused plugin has no reason: \(plugins)")
            struct Commands: Decodable { let commands: [SlashCommand] }
            _ = try await get(Commands.self, "api/commands", ["projectId": project, "workDir": work])
            _ = try await get(LibraryState.self, "api/library/updates", ["workDir": work])
        }
        await check("activity, notices and what a session waits for") {
            struct Wakeups: Decodable { let wakeups: [ActivityPopover.WakeupSummary] }
            struct Jobs: Decodable { let jobs: [ActivityPopover.JobSummary] }
            struct Entries: Decodable { let entries: [ActivityPopover.AuditEntry] }
            _ = try await get(Wakeups.self, "api/wakeups", ["projectId": project])
            _ = try await get(Jobs.self, "api/background-jobs", ["sessionId": "none"])
            _ = try await get(Entries.self, "api/audit/auto", ["cwd": work, "limit": "20"])
            try await SupervisorService.shared.postNotice(projectId: project, text: "Made-up notice", ttlHours: 1)
            let notice = try some(try await SupervisorService.shared.notices(projectId: project).first, "the notice")
            try need(notice.text == "Made-up notice" && notice.author == "user", "\(notice)")
            try await SupervisorService.shared.retireNotice(projectId: project, id: notice.id)
            try need(try await SupervisorService.shared.notices(projectId: project).isEmpty, "the notice stays")
            _ = try some(await SessionStopService.preview(sessionId: "none", projectId: project), "what a stop would end")
        }
        await check("every page of the supervisor, before it ever ran") {
            let service = SupervisorService.shared
            try need(try await service.status(projectId: project).mode == "off", "it is on")
            try need(try await service.inbox(projectId: project, state: "all").isEmpty, "cards in a new project")
            _ = try await service.ledger(projectId: project)
            _ = try await service.conversation(projectId: project)
            _ = try await service.follows(projectId: project)
            _ = try await service.queue(projectId: project)
            _ = try await service.merge(projectId: project)
            try need(try await service.lastAudit(projectId: project) == nil, "a check nobody made")
            @MainActor func page<T: SupervisorReadable>(_ route: SupervisorRoute, _ type: T.Type) async throws -> T {
                try some(T.read(try await service.read(route, projectId: project)), route.path)
            }
            try need(try await !page(.mandates, SupervisorMandates.self).categories.isEmpty, "no categories")
            _ = try await page(.grants, SupervisorGrants.self)
            _ = try await page(.commands, SupervisorCommands.self)
            _ = try await page(.pull, SupervisorPull.self)
            _ = try await page(.templates, SupervisorTemplates.self)
            _ = try await page(.notes, SupervisorNotes.self)
            _ = try await page(.machine, SupervisorMachine.self)
            _ = try await page(.reminders, SupervisorReminders.self)
            _ = try await page(.web, SupervisorWeb.self)
            _ = try await page(.report, SupervisorReport.self)
            _ = try some(SupervisorDecision.readAll(try await service.read(.decided, projectId: project)), "the decisions")
        }
    }

    /// 5. Turns with the stand-in.
    private func turns() async {
        await check("a card: allowed, and what the engine keeps of it") {
            let before = try await ContextService.shared.fetch(workDir: work, model: nil, personality: nil)
            try need(before.contextWindow > 0 && before.estimate.systemPrompt > 0, "\(before)")
            let ran = try await turn("one", "write the notes", strategy: "gated") { card in
                try await ChatService.shared.respondToConfirm(turnId: card.turnId, toolUseId: card.toolUseId, decision: .allow)
            }
            try need(ran.started?.marvinSessionId == "one" && ran.cards.map(\.toolName) == ["Write"], "\(ran)")
            try need(read("work/notes.md") == "made up\n", "the file was not written")
            try need(ran.unknown.isEmpty && !ran.messages.isEmpty, "events the app does not know: \(ran.unknown)")
            let usage = try some(ran.completed?.tokenUsage, "the turn's tokens")
            try need(usage.inputTokens != nil && usage.outputTokens != nil && ran.completed?.costUsd != nil, "\(usage)")
            let after = try await ContextService.shared.fetch(workDir: work, model: nil, personality: nil)
            try need(after.contextWindow == before.contextWindow, "another window: \(after)")
            let kept = try some(try await ChatService.shared.fetchSession(projectId: project, sessionId: "one"), "the transcript")
            let lost = kept.turns.compactMap { if case .unknown(let type, _) = $0 { return type } else { return nil } }
            try need(lost.isEmpty, "lines the app does not know: \(lost)")
            try need(kept.turns.contains { if case .confirmDecision(_, _, _, "allow", "user", _) = $0 { return true } else { return false } },
                     "the answer is not the user's")
            try git("add", "-A")
            try git("commit", "-qm", "notes")
        }
        await check("a card: refused, and what every other tab hears of the turn") {
            var heard: [SessionFeedEvent] = []
            let feed = Task { for try await event in ChatService.shared.liveFeed(projectId: project) { heard.append(event) } }
            defer { feed.cancel() }
            try await until("the project's feed") { heard.contains(.attached) }
            let ran = try await turn("two", "write the notes", strategy: "gated") { card in
                try await ChatService.shared.respondToConfirm(turnId: card.turnId, toolUseId: card.toolUseId, decision: .deny, denyMessage: "Not now.")
            }
            try need(ran.cards.count == 1 && ran.completed != nil, "\(ran)")
            try await until("the turn's start, its context and its end in the feed; it said \(heard)") {
                let two = heard.filter { $0.sessionId == "two" }
                return two.contains { if case .registered = $0 { return true } else { return false } }
                    && two.contains { if case .context(_, let load) = $0 { return load.tokens > 0 } else { return false } }
                    && two.contains { if case .ended(_, _, .completed, _) = $0 { return true } else { return false } }
            }
        }
        await check("a second message in the same session") {
            let ran = try await turn("one", "hello again")
            try need(ran.completed != nil && ran.started?.sdkSessionFresh != true, "\(ran)")
        }
        await check("a failed turn says why") {
            let ran = try await turn("three", "break it")
            try need(ran.error != nil || ran.completed != nil, "the turn has no end: \(ran)")
            let why = try some(ran.error, "the failure; it was \(String(describing: ran.completed)), messages \(ran.messages)")
            try need(!why.endedWithoutFailing && !why.error.isEmpty, "\(why)")
        }
        await check("a message for a running turn: not written, sent again, then stop") {
            let transcript = root.appendingPathComponent("data/sessions/\(project)/four.jsonl").path
            func may(_ mode: Int) throws { try FileManager.default.setAttributes([.posixPermissions: mode], ofItemAtPath: transcript) }
            let ran = try await turn("four", "wait for me", onStart: { _ in
                try await self.until("the stand-in waits") { FileManager.default.fileExists(atPath: self.root.appendingPathComponent("marks/waiting").path) }
                let more = ChatRequest(message: "turn left", cwd: self.work, projectId: self.project, marvinSessionId: "four", permissionStrategy: "auto")
                try may(0o400)
                do {
                    _ = try await ChatService.shared.injectMessage(request: more)
                    try may(0o600)
                    throw Wrong("a message that could not be kept was taken")
                } catch let error as ChatServiceError {
                    try may(0o600)
                    try self.need(ErrorText.plain(error).contains("could not be written"), ErrorText.plain(error))
                }
                _ = try await ChatService.shared.injectMessage(request: more)
            })
            try need(ran.completed != nil || ran.error != nil, "\(ran)")
            var again: (name: String, data: Data)?
            let stopped = try await turn("four", "wait for me", onStart: { _ in
                // The app opened again while the turn ran.
                for try await event in ChatService.shared.attachLive(marvinSessionId: "four") {
                    if case .unknown(let name, let data) = event { again = (name, data) }
                    break
                }
                try await Task.sleep(for: .milliseconds(500))
                try self.need(try await ChatService.shared.cancelTurn(marvinSessionId: "four", source: "live-check"), "nothing was running")
            })
            try need(again?.name == "resume.attached" && again.map { String(decoding: $0.data, as: UTF8.self).contains(stopped.started?.turnId ?? "?") } == true,
                     "the running turn is not found again: \(String(describing: again))")
            try need(stopped.error?.cancelled == true, "a stop is not told apart from a failure: \(String(describing: stopped.error))")
        }
        await check("sessions, their rows, records and costs") {
            let list = try await ChatService.shared.fetchSessions(projectId: project).sessions
            try need(Set(list.map(\.sessionId)) == ["one", "two", "three", "four"], "\(list.map(\.sessionId))")
            try need(list.allSatisfy { $0.firstUserMessage != nil && $0.turnCount > 0 }, "\(list)")
            let watch = try some(await ChatService.shared.fetchSessionWatch(projectId: project, ids: ["one", "four"], fresh: true), "the rows")
            try need(Set(watch.rows.map(\.marvinSessionId)).isSuperset(of: ["one", "four"]), "rows: \(watch.rows.map(\.marvinSessionId))")
            try need(watch.sidecarStartedAt != nil, "since when the engine runs is missing")
            try need(watch.rows.allSatisfy { $0.lastTurn != nil }, "no last turn: \(watch.rows.filter { $0.lastTurn == nil })")
            try need(watch.rows.first { $0.marvinSessionId == "one" }?.context?.text?.hasPrefix("ctx 500K / ") == true, "how full the context is: \(watch.rows.map(\.context))")
            let meta = try some(await SessionMetaService.load(projectId: project, sessionId: "one"), "the session's record")
            try need(meta.lastTurn != nil && meta.tree.mode == .shared, "\(meta)")
            _ = try await SessionMetaService.setTitle(projectId: project, sessionId: "one", title: "Notes")
            _ = try await ChangesService.shared.fetchChanges(cwd: work, marvinSessionId: "one")
            let plan = PlanStateWire(plans: [], activePlanId: nil)
            await PlanStateService.save(projectId: project, sessionId: "one", state: plan)
            _ = try some(await PlanStateService.load(projectId: project, sessionId: "one"), "the kept plan")
            let (data, _) = try await URLSession.shared.data(from: URL(string: "\(ServerConfig.baseURLString)/api/cost?projectId=\(project)")!)
            try need((try CostService.decode(data)?.turns ?? 0) > 0, "no turn was counted: \(String(decoding: data.prefix(600), as: UTF8.self))")
        }
    }

    /// 3. A card whose act changes before the click.
    private func cards() async {
        let service = SupervisorService.shared
        await check("the supervisor starts") {
            let on = try await service.control(projectId: project, action: "start", extra: ["charter": "Only made-up work."])
            try need(on.mode != "off", "\(on)")
        }
        for (name, last) in [("merge", "perform"), ("dismiss", "dismiss")] {
            await check("a card that changed before the click: \(name)") {
                let session = "tab-\(name)"
                _ = try await turn(session, "hello \(name)", tree: "worktree")
                let tree = try some(try await FilesService.shared.fetchWorktrees(cwd: work).worktrees?.first { $0.task.contains(session) || $0.branch.contains(name) || $0.slug.contains(name) }, "the tab's tree")
                @MainActor func commit(_ file: String) throws {
                    try "made up\n".write(toFile: tree.path + "/" + file, atomically: true, encoding: .utf8)
                    try git("add", file, in: tree.path)
                    try git("commit", "-qm", file, in: tree.path)
                }
                try commit("\(name)-1.md")
                // The branch of an open tab is decided when it closes.
                _ = try await SessionMetaService.close(projectId: project, sessionId: session, action: .keepBranch)
                try script([["name": "wake-\(name)", "match": "bring in \(name)", "steps": [
                    ["tool": "mcp__marvin-supervise__worktrees", "id": "m-\(name)", "input": ["op": "merge", "slugs": [tree.slug]]],
                    ["tool": "mcp__marvin-supervise__reply", "id": "r-\(name)", "input": ["text": "It is on a card."]],
                    ["say": "Asked."], ["result": [String: Any]()],
                ]]])
                try await service.sendMessage(projectId: project, text: "Please bring in \(name).")
                let shown = try await card("the supervisor's card") { $0.rawAct?.input?.prettyText.contains("\"\(tree.slug)\"") == true }
                try need(shown.rawAct?.digest != nil && shown.actions.contains { $0.id == "perform" }, "\(shown)")
                try commit("\(name)-2.md")
                @MainActor func changed(_ item: SupervisorInboxItem, _ action: String) async throws -> SupervisorInboxItem {
                    do { _ = try await service.act(projectId: project, item: item, actionId: action) } catch SupervisorServiceError.changed(let now) { return now }
                    throw Wrong("\(action) was done to a card that had changed")
                }
                let now = try await changed(shown, "perform")
                try need(now.id == shown.id && now.rawAct?.digest != shown.rawAct?.digest, "the card came back as it was")
                // The old card once more: it answers for an act that is no longer on it.
                let again = try await changed(shown, last)
                _ = try await service.act(projectId: project, item: again, actionId: last)
                let closed = try some(try await service.inbox(projectId: project, state: "all").first { $0.id == shown.id }, "the closed card")
                try need(closed.state == (last == "dismiss" ? "dismissed" : "resolved"), closed.state)
                try need(FileManager.default.fileExists(atPath: "\(work)/\(name)-2.md") == (last == "perform"), "the branch is not where the click put it")
            }
        }
        await check("what the supervisor did, in its log, chat and decisions") {
            try need(try await !service.ledger(projectId: project).entries.isEmpty, "the log is empty")
            let lines = try await service.conversation(projectId: project)
            try need(lines.count >= 2, "\(lines)")
            _ = try some(SupervisorDecision.readAll(try await service.read(.decided, projectId: project)), "the decisions")
        }
    }

    /// 6. Mandates, the pause and the emergency stop.
    private func mandates() async {
        let service = SupervisorService.shared
        func view() async throws -> SupervisorMandates {
            try some(SupervisorMandates.read(try await service.read(.mandates, projectId: project)), "the mandates")
        }
        func propose(_ draft: SupervisorMandateDraft) async throws {
            try await service.change(.mandates, draft.proposeBody(projectId: project))
            let asked = try await card("the card of the mandate") { SupervisorCards.isRight($0) }
            try need(SupervisorCards.asked(asked) != nil && asked.rawAct?.input != nil, "\(asked)")
            _ = try await service.act(projectId: project, item: asked, actionId: "approve")
        }
        await check("a mandate: draft, approve, narrow, revoke") {
            var draft = SupervisorMandateDraft(category: "questions", view: try await view())
            try need(draft.problem(try await view()) == nil, "the first draft is refused")
            try await propose(draft)
            let shadow = try some(try await view().standing("questions", program: false), "the mandate")
            try need(!shadow.on && shadow.perDay == 20 && shadow.expiresAt != nil, "\(shadow)")
            draft = SupervisorMandateDraft(shadow)
            draft.on = true
            try need(draft.change(from: shadow) == .wider, "turning it on is not wider")
            try await propose(draft)
            let on = try some(try await view().standing("questions", program: false), "the mandate that is on")
            try need(on.on, "\(on)")
            draft = SupervisorMandateDraft(on)
            draft.perDay = 5
            try await service.change(.mandates, draft.narrowBody(projectId: project, from: on))
            try need(try await view().standing("questions", program: false)?.perDay == 5, "it did not get narrower")
            try await service.change(.mandates, SupervisorMandateDraft.withdrawBody(projectId: project, id: on.id))
            try need(try await view().standing("questions", program: false) == nil, "it still stands")
        }
        await check("pause, resume, emergency stop and release") {
            try need(try await service.control(projectId: project, action: "pause").pause != nil, "not paused")
            try need(try await service.control(projectId: project, action: "resume").pause == nil, "still paused")
            try need(try await service.control(projectId: project, action: "stop-all").stop != nil, "not stopped")
            try need(try await service.control(projectId: project, action: "release").stop == nil, "still stopped")
        }
    }

    /// 7. What the user sets on the pages of the supervisor, and what the page then shows.
    private func pages() async {
        let service = SupervisorService.shared
        @MainActor func page<T: SupervisorReadable>(_ route: SupervisorRoute, _ type: T.Type, _ query: [URLQueryItem] = []) async throws -> T {
            try some(T.read(try await service.read(route, projectId: project, query: query)), route.path)
        }
        /// Clicked as the user would.
        @MainActor func approve(_ what: String, _ wanted: (SupervisorInboxItem) -> Bool) async throws {
            let asked = try await card(what) { $0.state == "open" && wanted($0) }
            _ = try await service.act(projectId: project, item: asked, actionId: try some(asked.actions.first { $0.role != "dismiss" }, "the way to approve it").id)
        }
        await check("reminders, the Mac's limits, web sites, notes and the daily report") {
            try await service.change(.reminders, SupervisorReminders.body(after: 45, quiet: ("22:00", "07:00")))
            try need(try await page(.reminders, SupervisorReminders.self) == SupervisorReminders(afterMinutes: 45, quietFrom: "22:00", quietTo: "07:00"), "the reminders")
            try await service.change(.machine, SupervisorMachine.body(["minFreeDiskGb": 1, "maxProgramGb": 512], stopPrograms: false))
            try need(try await page(.machine, SupervisorMachine.self).limits == ["minFreeDiskGb": 1, "maxProgramGb": 512], "the limits")
            try await service.change(.web, SupervisorWeb.body(projectId: project, domains: ["docs.example.com"], perDay: 3))
            let web = try await page(.web, SupervisorWeb.self)
            try need(web.domains == ["docs.example.com"] && web.perDay == 3, "\(web)")
            try await service.change(.notes, SupervisorNotes.writeBody(projectId: project, name: "greeting", text: "Made up."))
            try need(try await page(.notes, SupervisorNotes.self).notes.first?.text == "Made up.", "the note")
            try await service.change(.report, SupervisorReport.body(projectId: project, schedule: .at("18:00", days: [])))
            try need(try await page(.report, SupervisorReport.self).schedule != nil, "the time of the report")
        }
        await check("texts for new tabs, and what the supervisor takes from the backlog") {
            try write("work/docs/frame.md", "Do this: {{task}}\n")
            try git("add", "docs/frame.md")
            try git("commit", "-qm", "frame")
            let shown = try some(try await page(.templates, SupervisorTemplates.self, [URLQueryItem(name: "path", value: "docs/frame.md")]).shown, "the text")
            try need(shown.text == "Do this: {{task}}\n", "\(shown)")
            try await service.change(.templates, SupervisorTemplates.approveBody(projectId: project, name: "frame", kind: "template", shown: shown))
            try need(try await page(.templates, SupervisorTemplates.self).files.first?.name == "frame", "the approved text")
            let pull = try await page(.pull, SupervisorPull.self)
            try await service.change(.pull, SupervisorPull.setBody(projectId: project, policy: pull.proposed("shadow")))
            let now = try await page(.pull, SupervisorPull.self)
            try need(now.stage == "shadow" && now.digest != nil, "\(now)")
        }
        await check("a command, an exception, the queue's guard and the standing merge") {
            var draft = SupervisorCommandDraft()
            draft.name = "greet"
            draft.command = "echo hello"
            draft.addTime(.at("18:00", days: []))
            try need(draft.problem(try await page(.commands, SupervisorCommands.self)) == nil, "the draft is refused")
            try await service.change(.commands, draft.body(projectId: project))
            try await approve("the card of the command") { $0.rawAct?.input?.prettyText.contains("echo hello") == true }
            try need(try await page(.commands, SupervisorCommands.self).commands.first?.name == "greet", "the command")
            let command = SupervisorGrants.command("git push origin main", folder: work)
            try await service.change(.grants, SupervisorGrants.proposeBody(projectId: project, sessionId: "one", command: command, expiresAt: Date().addingTimeInterval(3600)))
            try await approve("the card of the exception") { $0.rawAct?.input?.prettyText.contains("git push origin main") == true }
            try need(try await page(.grants, SupervisorGrants.self).open.count == 1, "the exception")
            try await service.queueAction(SupervisorQueuePresentation.capBody(projectId: project, cap: 2))
            try await service.queueAction(SupervisorQueuePresentation.proposeGuardBody(projectId: project, command: "true"))
            try await approve("the card of the guard") { $0.rawAct?.toolName == "propose_guard" }
            let queue = try await service.queue(projectId: project)
            try need(queue.cap == 2 && queue.guardRef?.command == "true", "\(queue)")
            try await service.mergeAction(SupervisorMergePresentation.proposeBody(projectId: project, target: "main", gate: "true", validDays: 1, timeoutMinutes: 5, holds: []))
            try await approve("the card of the merge") { $0.rawAct?.toolName == "propose_merge" }
            try need(try await service.merge(projectId: project).targets.first?.target == "main", "the standing merge")
        }
        await check("a plan with steps, and a notice that stays") {
            let step = PlanStep(content: "[1] Greet", status: "in_progress", activeForm: "Greeting", subtasks: [])
            let plan = Plan(id: "greeting", title: "Greeting", text: "# Greeting\n1. Greet\n", path: nil, steps: [step])
            await PlanStateService.save(projectId: project, sessionId: "one", state: PlanStateWire(plans: [plan], activePlanId: "greeting"))
            try need(await PlanStateService.load(projectId: project, sessionId: "one")?.plans == [plan], "the plan came back changed")
            try await service.postNotice(projectId: project, text: "Made up, and it stays", ttlHours: 2)
        }
    }

    /// 4. Rule sets, the user's own rule and a rule from a finding.
    private func rules() async {
        let practice = PracticeService.shared
        await check("rule sets: preview, switch and back") {
            let first = try await practice.load(projectId: project)
            try need(first.working?.isEmpty == false && first.choice != nil && first.setsDamaged == false, "\(String(describing: first.choice))")
            let preview = try await practice.previewSet(projectId: project, set: "blank", from: nil, forNew: false)
            try need(preview.endsReview && preview.warning != nil && !preview.off.isEmpty, "\(preview)")
            try await refused("a switch without the yes") {
                _ = try await practice.chooseSet(projectId: project, set: "blank", from: nil, forNew: false, confirmed: false)
            }
            try need(try await practice.chooseSet(projectId: project, set: "blank", from: nil, forNew: false, confirmed: true).choice?.set == "blank", "not switched")
            try need(try await practice.chooseSet(projectId: project, set: "template", from: nil, forNew: false, confirmed: true).choice?.set == "template", "not switched back")
            try need(try await practice.chooseSet(projectId: project, set: "own", from: "template", forNew: false, confirmed: false).choice?.set == "own", "not the user's own list")
        }
        await check("the review rule asks before it goes off") {
            let off: [String: Any] = ["id": "builtin:ship-review", "on": false]
            try need(try await practice.warning(projectId: project, change: off) != nil, "no question")
            try await refused("a change without the yes") { _ = try await practice.changeWorking(projectId: project, change: off, confirmed: false) }
            func review(_ v: PracticeView) -> Bool? { v.working?.first { $0.id == "builtin:ship-review" }?.on }
            try need(review(try await practice.changeWorking(projectId: project, change: off, confirmed: true)) == false, "still on")
            let on: [String: Any] = ["id": "builtin:ship-review", "on": true]
            try need(try await practice.warning(projectId: project, change: on) == nil, "a question for turning it on")
            try need(review(try await practice.changeWorking(projectId: project, change: on, confirmed: false)) == true, "still off")
        }
        await check("the row of the review rule asks the same question") {
            let id = "builtin:ship-review"
            func tier(_ v: PracticeView) -> String? { v.rules.first { $0.id == id }?.tier }
            do {
                _ = try await practice.updateRule(projectId: project, id: id, tier: "nudge")
                throw Wrong("the review got weaker without the yes")
            } catch PracticeError.asks(let question) { try need(question.hasSuffix("."), "no sentence: \(question)") }
            try need(tier(try await practice.load(projectId: project)) == "deny", "changed before the yes")
            try need(tier(try await practice.updateRule(projectId: project, id: id, tier: "nudge", confirmed: true)) == "nudge", "not changed after it")
            try need(tier(try await practice.updateRule(projectId: project, id: id, tier: "deny")) == "deny", "not back")
        }
        await check("the user's own rule: try, add, retire") {
            var form = PracticeRuleForm()
            form.text = "Leave the generated files alone."
            form.paths = "generated/**"
            _ = try await practice.tryRule(projectId: project, own: form.body)
            let rule = try some(try await practice.createOwn(projectId: project, own: form.body).rules.first { $0.message.contains("generated files") }, "the rule")
            try need(rule.tier == "deny" && rule.status == "active", "\(rule)")
            let after = try await practice.updateRule(projectId: project, id: rule.id, status: "retired")
            try need(after.rules.first { $0.id == rule.id }?.status == "retired", "it is not retired")
        }
        await check("a finding becomes a rule with the text on the screen") {
            for n in 1...3 {
                let file = "data/sessions/\(project)/made-up-\(n).jsonl"
                try write(file, Self.unreviewed(n))
                // One that changed just now counts as a session that still runs.
                try FileManager.default.setAttributes([.modificationDate: Date().addingTimeInterval(-86400 * Double(n))], ofItemAtPath: root.appendingPathComponent(file).path)
            }
            let view = try await practice.run(projectId: project, force: true)
            let finding = try some(view.findings.first { $0.id == "ship.unreviewed" }, "the finding; there are \(view.findings.map(\.id))")
            let offer = try some(PracticeConsent.Offer(text: finding.ruleText, tier: finding.tier), "the rule's text and tier")
            try await refused("another text") {
                _ = try await practice.approve(projectId: project, id: finding.id, tier: offer.tier, global: false, shown: "Another text.")
            }
            let after = try await practice.approve(projectId: project, id: finding.id, tier: offer.tier, global: false, shown: finding.ruleText ?? "")
            try need(after.rules.contains { $0.fingerprint == finding.id && $0.status == "active" }, "no rule came of it")
        }
    }

    /// A session that commits a change of the pipeline without a review.
    private static func unreviewed(_ n: Int) -> String {
        let at = Date().addingTimeInterval(-86400 * Double(n)).ISO8601Format()
        let call: [String: Any] = ["type": "tool_use", "id": "t\(n)", "name": "Bash", "input": ["command": "git add .gitlab-ci.yml && git commit -m ci"]]
        let lines: [[String: Any]] = [
            ["type": "turn.user", "at": at, "message": "commit it"],
            ["type": "turn.started", "at": at, "turnId": "t-\(n)", "marvinSessionId": "made-up-\(n)"],
            ["type": "cli.event", "at": at, "event": ["type": "assistant", "message": ["content": [call]]]],
            ["type": "turn.completed", "at": at, "costUsd": 0.5],
        ]
        return lines.map { String(decoding: (try? JSONSerialization.data(withJSONObject: $0)) ?? Data(), as: UTF8.self) + "\n" }.joined()
    }

    /// The engine says no, in a sentence and not as a bare status.
    private func refused(_ what: String, _ body: () async throws -> Void) async throws {
        do { try await body() } catch {
            let said = ErrorText.plain(error)
            try need(said != ErrorText.fallback && !said.contains("HTTP ") && said.contains(" "), "\(what): no plain sentence: \(said) (\(error))")
            print("      \(what): \(said)")
            return
        }
        throw Wrong("\(what) was accepted")
    }

    /// 2. Every route that only the user may use: closed without the key, open to what the app sends.
    /// Harmless bodies: nothing is found, installed or fetched.
    private func usersOnly() async {
        let calls: [(String, String, [String: Any])] = [
            ("POST", "api/library/check", [:]), ("POST", "api/library/preview", ["id": "skill:none"]),
            ("POST", "api/library/apply", ["all": [String]()]), ("POST", "api/library/back", ["id": "skill:none", "kept": "x"]),
            ("POST", "api/library/remove", ["id": "skill:none"]),
            ("POST", "api/library/source", ["id": "skill:none", "url": "https://example.invalid/x"]), ("POST", "api/library/prefs", ["look": false]),
            ("POST", "api/skills/add", ["url": "nonsense", "scope": "user-global"]), ("POST", "api/plugins/install", ["url": "nonsense"]),
            ("POST", "api/plugins", ["workDir": work, "enabled": [String]()]),
            ("POST", "api/practice", ["config": [String: Any]()]), ("POST", "api/practice/run", ["projectId": project]),
            ("POST", "api/practice/fit", ["apply": false]), ("POST", "api/practice/draft", ["projectId": project, "id": "none"]),
            ("POST", "api/practice/rules", ["projectId": project, "id": "none"]), ("POST", "api/practice/set", ["projectId": project, "set": "template", "dryRun": true]),
            ("POST", "api/practice/findings", ["projectId": project, "id": "none", "action": "dismiss"]),
            ("PATCH", "api/models/roles", ["role": "supervisor", "effort": "low"]),
            ("POST", "api/auth/config", ["mode": "api-key", "apiKey": "sk-made-up", "provider": "anthropic"]), ("DELETE", "api/auth/config", [:]),
        ]
        for (method, path, body) in calls {
            await check("only the user: \(method) /\(path)") {
                var request = URLRequest(url: ServerConfig.baseURL.appendingPathComponent(path))
                request.httpMethod = method
                request.setValue("application/json", forHTTPHeaderField: "Content-Type")
                request.setValue("1", forHTTPHeaderField: "x-marvin-client")
                request.httpBody = try JSONSerialization.data(withJSONObject: body)
                func answer(_ got: (Data, URLResponse)) -> (status: Int, code: String, text: String) {
                    let json = (try? JSONSerialization.jsonObject(with: got.0)) as? [String: Any]
                    return ((got.1 as? HTTPURLResponse)?.statusCode ?? 0, json?["code"] as? String ?? "", String(decoding: got.0.prefix(300), as: UTF8.self))
                }
                let bare = answer(try await URLSession.shared.data(for: request))
                try need(bare.status == 403 && bare.code == "user-only", "open to every program: \(bare)")
                let own = answer(try await UserKey.send(request))
                try need(own.status != 403 && own.status != 405 && own.status < 500, "closed to the app: \(own)")
            }
        }
    }

    /// 2. The key. Last, because the app forgets the right one here.
    private func key() async {
        let service = SupervisorService.shared
        await check("without the right key nothing is the user's") {
            // As after another program took the engine's place: this key is not its key.
            UserKey.shared.handOver(to: Process())
            try await refused("the supervisor's start") { _ = try await service.control(projectId: project, action: "start") }
            try await refused("a mandate") {
                try await service.change(.mandates, SupervisorMandateDraft(category: "questions", view: SupervisorMandates()).proposeBody(projectId: project))
            }
            try await refused("a weaker rule") {
                _ = try await PracticeService.shared.changeWorking(projectId: project, change: ["id": "builtin:ship-review", "on": false], confirmed: true)
            }
            try await service.sendMessage(projectId: project, text: "Who am I?")
            let line = try some(try await service.conversation(projectId: project).last { $0.text.contains("Who am I?") }, "the message")
            try need(line.author == "external", "another program's words count as the user's: \(line)")
        }
    }
}
