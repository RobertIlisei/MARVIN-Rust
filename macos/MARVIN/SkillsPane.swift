// SkillsPane — the Skills screen of the left area (ADR-0025).
//
// The layout is `PaneLibrary`, shared with Plugins. This file supplies its data
// and words, the sheets, and the calls:
//
//   Installed   ~/.claude/skills (a switch per project) and .marvin/skills (always on)
//   Updates     what waits, and sources to confirm (`LibraryUpdatesModel`, ADR-0154)
//   Suggested   from the project's fingerprint, from the model (ADR-0028), and
//               the review reminder
//
// All data comes from `GET /api/skills?workDir=…`, read again when the project
// changes, on Refresh and after a write.
//
// Trust contract per ADR-0025:
//   • view    — shows SKILL.md read-only.
//   • install and build, from the fingerprint — copy a prompt; the person runs it.
//   • reviewed — writes <workDir>/.marvin/skills.md; "remind me again" deletes it.

import AppKit
import MARVINLogic
import SwiftUI

// MARK: - Wire types (decoded from /api/skills)

/// Recorded install provenance for one skill (ADR-0071).
struct SkillSourceInfo: Decodable {
    let url: String?
    let installedAt: String
    let lastUpdated: String
}

struct SkillsIndexResponse: Decodable {
    let fingerprint: FingerprintBlock
    let suggestions: [Suggestion]
    let userGlobal: [InstalledSkill]
    let projectLocal: [ProjectLocalSkill]
    let audit: AuditBlock
    let discovered: DiscoveredBlock?
    /// ADR-0037 — which installed skills are ACTIVE for this project.
    let enablement: Enablement?

    struct Enablement: Decodable {
        let active: [String]
        let explicit: Bool
        let core: [String]
    }

    struct FingerprintBlock: Decodable {
        let tags: [String]
        let detectedAt: String
    }

    struct Suggestion: Decodable, Identifiable {
        let name: String
        let verb: String          // "install" | "build"
        let matchedTags: [String]
        let rationale: String
        let alreadyInstalled: Bool
        let scope: String          // "user-global" | "project-local"

        var id: String { "\(verb):\(name)" }
    }

    struct InstalledSkill: Decodable, Identifiable {
        let name: String
        let description: String
        let path: String
        /// Where it was fetched from (ADR-0071); nil when nothing is recorded.
        let source: SkillSourceInfo?
        /// It loads; what makes it hard for MARVIN to choose.
        let loadIssue: SkillLoadIssue?
        var id: String { path }
    }

    /// Why the agent's skill loader will skip a SKILL.md, or register it
    /// under a name its frontmatter disagrees with. `blocked` means the
    /// `Skill` tool has never heard of it — the pane used to show these as
    /// active, which is how MARVIN came to call one 29 times.
    struct SkillLoadIssue: Decodable {
        let blocked: Bool
        let reason: String
    }

    struct ProjectLocalSkill: Decodable, Identifiable {
        let name: String
        let description: String
        let path: String
        let shadowsUserGlobal: Bool
        let source: SkillSourceInfo?
        let loadIssue: SkillLoadIssue?
        var id: String { path }
    }

    struct AuditBlock: Decodable {
        let decided: Bool
        let skillsMdPath: String
        let decisionLine: String?
    }

    /// LLM-discovered build suggestions (ADR-0028, development branch).
    /// Populated by POST /api/skills/discover; null on a stable build that
    /// doesn't yet have the discoverer wired.
    struct DiscoveredBlock: Decodable {
        let suggestions: [DiscoveredSuggestion]
        let discoveredAt: String?
        let costCents: Int?
        let stale: Bool
    }

    struct DiscoveredSuggestion: Decodable, Identifiable {
        let name: String
        let description: String
        let rationale: String
        let suggestedBody: String
        var id: String { name }
    }
}

// MARK: - View

@MainActor struct SkillsPane: View {
    @Environment(MarvinBridge.self) private var bridge

    @State private var index: SkillsIndexResponse?
    /// Which project `index` was read for, and the switches still being saved.
    @State private var sync = LibrarySync()
    @State private var loadError: String?
    @State private var inFlightAction: String?
    /// The outcome of the last action, with its kind (ADR-0114).
    ///
    /// Every outcome used to render in one clipboard-icon strip that cleared
    /// itself after three or four seconds, so "Installed: x" and "Discovery
    /// failed: …" were the same pixels and the failure was the one certain to
    /// vanish unread. `PaneNotice.dismissal` decides by kind now.
    @State private var notice: PaneNotice?
    /// The tab, the filter, the selected row and whether its detail is open.
    @State private var place: LibraryPlace
    @State private var groups = PaneCollapseStore(pane: "skills")
    /// Skill content shown in the View sheet. Loaded via /api/skills/content,
    /// which whitelists ~/.claude/skills/ and <workDir>/.marvin/skills/.
    /// Skills live outside the project workDir so the standard sandboxed
    /// file viewer can't open them.
    @State private var viewedSkill: ViewedSkill?
    /// In-flight discovery state — ADR-0028 development-branch feature.
    /// The projects with a POST /api/skills/discover open; the section UI shows
    /// a spinner during that window.
    @State private var discovering: Set<String> = []
    /// Per-suggestion build-in-flight state — keyed by suggestion name so
    /// clicking Build on one suggestion doesn't disable Build on the others.
    @State private var buildingSuggestion: String?
    /// Detailed-explanation popover for a discovered suggestion's rationale + body.
    @State private var inspectedDiscovered: SkillsIndexResponse.DiscoveredSuggestion?

    /// New versions: the shared model, and this pane's sheets and outcomes.
    @State private var desk: LibraryUpdateDesk

    /// The snapshot harness shows the pane with a fixed answer of the engine and
    /// at a place in it (`SurfaceSnapshotPaneKit`); nothing else passes arguments.
    init(library: LibraryUpdatesModel = .shared, seedPlace: LibraryPlace = LibraryPlace()) {
        _desk = State(initialValue: LibraryUpdateDesk(one: "skill", model: library))
        _place = State(initialValue: seedPlace)
    }

    // ADR-0039 — "Add from GitHub" sheet state.
    @State private var addSheetOpen = false
    @State private var addURL = ""
    @State private var addScope = "user-global"
    @State private var addBusy = false
    @State private var addError: String?
    /// Pick-list returned when the repo holds >1 skill.
    @State private var addCandidates: [AddCandidate] = []
    @State private var addSelected: Set<String> = []
    /// Marketplace plugin pick-list (phase B) + the marketplace name.
    @State private var addPlugins: [AddCandidate] = []
    @State private var addMarketplace: String?

    struct AddCandidate: Decodable, Identifiable {
        let name: String
        let displayName: String?
        let description: String?
        var id: String { name }
        var title: String { displayName ?? name }
    }

    /// The currently-displayed skill in the View sheet.
    struct ViewedSkill: Identifiable, Equatable {
        let name: String
        let path: String
        let content: String
        var id: String { path }
    }

    var body: some View {
        PaneLibrary(words: Self.words, model: model, place: $place, groups: groups)
        .task(id: bridge.projectWorkDir) {
            await refresh()
        }
        .sheet(item: $viewedSkill) { skill in
            skillViewerSheet(skill)
        }
        .sheet(item: $inspectedDiscovered) { suggestion in
            discoveredDetailSheet(suggestion)
        }
        .sheet(isPresented: $addSheetOpen) { addFromGitSheet }
        .libraryUpdateSheets(desk) { await refresh() }
        // A pane absorbs compression and clips; it never negotiates for
        // width. All seven stay mounted in one ZStack, so the widest
        // intrinsic minimum among them becomes the sidebar's, and the
        // overflow pushes the 44pt rail off the left edge (ADR-0114).
        // Nor for height, or the column is pushed up under the title bar.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
    }

    // MARK: - Add from GitHub (ADR-0039)

    var addFromGitSheet: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Add a skill from GitHub",
                message: "Paste a repository with one skill, several skills or a plugin marketplace. MARVIN copies the skill folders in and runs nothing from the repository. A third-party skill can carry scripts, so add only sources you trust."
            )
            TextField("https://github.com/owner/repo", text: $addURL)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("Repository URL")
                .help("A repository, or one folder in it: …/tree/main/skills/name")
                .onSubmit { Task { await fetchSkills() } }
            Picker("Install to", selection: $addScope) {
                Text("All projects (~/.claude/skills)").tag("user-global")
                Text("This project (.marvin/skills)").tag("project-local")
            }
            .pickerStyle(.radioGroup)
            // The shared bridge, so the sheet renders on its own too.
            .disabled(MarvinBridge.shared.projectWorkDir == nil && addScope == "project-local")

            // Marketplace (phase B): pick a plugin → installs its skills.
            if !addPlugins.isEmpty {
                MarvinDivider()
                MarvinSectionLabel("Marketplace \(addMarketplace.map { "“\($0)”" } ?? ""): install one plugin's skills")
                ScrollView {
                    VStack(alignment: .leading, spacing: MarvinSpace.m) {
                        ForEach(addPlugins) { p in
                            HStack(alignment: .top, spacing: MarvinSpace.m) {
                                candidate(p.title, p.description)
                                Spacer()
                                Button("Install") { Task { await fetchSkills(plugin: p.name) } }
                                    .controlSize(.small)
                                    .disabled(addBusy)
                            }
                        }
                    }
                }
                // fixed: a list in a sheet; the sheet sizes to it
                .frame(height: 200)
            }
            // Multi-skill repo: pick which skills.
            if !addCandidates.isEmpty {
                MarvinDivider()
                MarvinSectionLabel("This repository has several skills. Pick which to install.")
                ScrollView {
                    VStack(alignment: .leading, spacing: MarvinSpace.s) {
                        ForEach(addCandidates) { c in
                            Toggle(isOn: Binding(
                                get: { addSelected.contains(c.name) },
                                set: { on in if on { addSelected.insert(c.name) } else { addSelected.remove(c.name) } }
                            )) {
                                candidate(c.name, c.description)
                            }
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                // fixed: a list in a sheet; the sheet sizes to it
                .frame(height: 200)
            }

            if let err = addError {
                Label(err, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            MarvinSheetFooter(leading: {
                if addBusy { ProgressView().controlSize(.small) }
            }, actions: {
                Button("Cancel", role: .cancel) { addSheetOpen = false }
                    .keyboardShortcut(.cancelAction)
                Button(addCandidates.isEmpty ? "Fetch and Install" : "Install Selected") {
                    Task { await fetchSkills() }
                }
                .buttonStyle(.borderedProminent)
                .disabled(addBusy || addURL.trimmingCharacters(in: .whitespaces).isEmpty
                          || (!addCandidates.isEmpty && addSelected.isEmpty))
            })
        }
        .marvinSheet(width: 520)
    }

    private func candidate(_ name: String, _ description: String?) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(name).font(MarvinFont.code)
            if let description, !description.isEmpty {
                Text(description)
                    .font(MarvinFont.detail)
                    .foregroundStyle(MarvinTheme.textMuted)
                    .lineLimit(2)
            }
        }
    }

    private func fetchSkills(plugin: String? = nil) async {
        let url = addURL.trimmingCharacters(in: .whitespaces)
        guard !url.isEmpty else { return }
        await MainActor.run { addBusy = true; addError = nil }
        defer { Task { @MainActor in addBusy = false } }

        let project = bridge.projectWorkDir
        var body: [String: Any] = ["url": url, "scope": addScope]
        if addScope == "project-local", let project { body["workDir"] = project }
        if !addSelected.isEmpty { body["only"] = Array(addSelected) }
        if let plugin { body["plugin"] = plugin }

        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/skills/add"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        req.timeoutInterval = 90
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)

        struct AddResponse: Decodable {
            let installed: [Installed]?
            let available: [AddCandidate]?
            let marketplace: Marketplace?
            let error: String?
            struct Installed: Decodable { let name: String }
            struct Marketplace: Decodable { let name: String; let plugins: [AddCandidate] }
        }
        do {
            let (data, resp) = try await UserKey.send(req)
            let decoded = try? JSONDecoder().decode(AddResponse.self, from: data)
            if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                await MainActor.run { addError = decoded?.error ?? "Add failed (HTTP \(http.statusCode))." }
                return
            }
            if let mkt = decoded?.marketplace, !mkt.plugins.isEmpty {
                await MainActor.run { addPlugins = mkt.plugins; addMarketplace = mkt.name; addCandidates = []; addError = nil }
                return
            }
            if let available = decoded?.available, !available.isEmpty {
                await MainActor.run { addCandidates = available; addPlugins = []; addError = nil }
                return
            }
            if let installed = decoded?.installed, !installed.isEmpty {
                await MainActor.run {
                    flash("Installed\(addScope == "project-local" ? elsewhere(project) : ""): \(installed.map { $0.name }.joined(separator: ", "))")
                    addSheetOpen = false
                    addURL = ""; addCandidates = []; addSelected = []
                    addPlugins = []; addMarketplace = nil
                }
                await refresh()
                await MainActor.run { if project == bridge.projectWorkDir { reveal(installed.first?.name) } }
                return
            }
            await MainActor.run { addError = decoded?.error ?? "Nothing was installed." }
        } catch {
            await MainActor.run { addError = ErrorText.plain(error) }
        }
    }

    // MARK: - Discovered (LLM) suggestions section (ADR-0028)

    func discoveredDetailSheet(_ s: SkillsIndexResponse.DiscoveredSuggestion) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: s.name, symbol: "sparkles", tint: MarvinTheme.plan, message: s.description)
            ScrollView {
                VStack(alignment: .leading, spacing: MarvinSpace.l) {
                    VStack(alignment: .leading, spacing: MarvinSpace.s) {
                        MarvinSectionLabel("Why this project could use it")
                        Text(s.rationale)
                            .font(MarvinFont.body)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    VStack(alignment: .leading, spacing: MarvinSpace.s) {
                        MarvinSectionLabel("Proposed SKILL.md")
                        Text(s.suggestedBody)
                            .font(MarvinFont.code)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                            .padding(MarvinSpace.m)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            MarvinSheetFooter {
                Button("Close", role: .cancel) { inspectedDiscovered = nil }
                    .keyboardShortcut(.cancelAction)
#if !MARVIN_RUST
                Button("Build Skill") { Task { await buildDiscovered(s); inspectedDiscovered = nil } }
                    .buttonStyle(.borderedProminent)
#endif
            }
        }
        .padding(MarvinSpace.sheet)
        .frame(minWidth: 560, idealWidth: 720, minHeight: 440, idealHeight: 560)
    }

    /// A non-2xx from `/api/skills/discover`. Its own type so the message the
    /// user sees names the status and the server's reason, rather than the
    /// generic URLError text that a swallowed 500 would never have produced.
    private enum DiscoveryError: LocalizedError {
        case server(status: Int, detail: String?)
        var errorDescription: String? {
            switch self {
            case let .server(status, detail):
                return detail.map { "\($0) (HTTP \(status))" } ?? "server returned HTTP \(status)"
            }
        }
    }

    private func runDiscovery() async {
        guard let workDir = shownProject, !discovering.contains(workDir) else { return }
        discovering.insert(workDir)
        defer { Task { @MainActor in _ = self.discovering.remove(workDir) } }

        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/skills/discover"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        // Clears the discoverer's own 600s cap so a slow-but-working run is
        // never cut off client-side and reported as a failure.
        req.timeoutInterval = 660
        // Discovery runs on the SELECTED EXECUTOR. Sending it is the point:
        // whatever the user picked — including any OpenRouter slug — is what
        // should answer, and the server passes a supplied model through
        // verbatim rather than second-guessing it.
        //
        // This briefly looked like the bug. It was not: measured 2026-08-30,
        // `claude-opus-5` 500'd at 122s against the then-120s cap, and the
        // same model against the raised cap returned 4 suggestions in **81s**.
        // The model was never too big; the cap was too tight, and the swallowed
        // 500 below made a timeout look like a dead button.
        var body: [String: Any] = ["workDir": workDir]
        if let executor = bridge.executorModel, !executor.isEmpty {
            body["model"] = executor
        }
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        do {
            let (data, resp) = try await UserKey.send(req)
            // A 500 carrying a JSON body is NOT a URLSession error, so without
            // this check the failure was swallowed whole: no toast, no error,
            // and `refresh()` re-read an unchanged cache. That is exactly what
            // "I click it and nothing happens" was.
            if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                let detail = (try? JSONSerialization.jsonObject(with: data) as? [String: Any])?["error"] as? String
                throw DiscoveryError.server(status: http.statusCode, detail: detail)
            }
            await refresh()  // re-read /api/skills which now includes the cached discovery
        } catch {
            await MainActor.run {
                self.fail("Discovery failed\(elsewhere(workDir))", ErrorText.plain(error))
            }
            try? await Task.sleep(nanoseconds: 4_000_000_000)
        }
    }

    private func buildDiscovered(_ s: SkillsIndexResponse.DiscoveredSuggestion) async {
        guard let workDir = shownProject else { return sayListIsOld() }
        await MainActor.run { self.buildingSuggestion = s.name }
        defer { Task { @MainActor in self.buildingSuggestion = nil } }

        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/skills/scaffold"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        let body: [String: Any] = [
            "workDir": workDir,
            "name": s.name,
            "description": s.description,
            "body": s.suggestedBody,
        ]
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        do {
            let (data, response) = try await UserKey.send(req)
            if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
                let detail = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
                    ?? "HTTP \(http.statusCode)"
                await MainActor.run {
                    self.fail("Could not build the skill\(elsewhere(workDir))", detail)
                }
            } else {
                await MainActor.run {
                    self.flash("Built \(s.name)\(elsewhere(workDir)) at .marvin/skills/\(s.name)/")
                }
            }
            try? await Task.sleep(nanoseconds: 3_500_000_000)
            await refresh()
        } catch {
            await MainActor.run {
                self.fail("Could not build the skill\(elsewhere(workDir))", ErrorText.plain(error))
            }
            try? await Task.sleep(nanoseconds: 4_000_000_000)
        }
    }

    // MARK: - Skill viewer sheet

    @ViewBuilder
    func skillViewerSheet(_ skill: ViewedSkill) -> some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(title: skill.name, symbol: "scroll", message: skill.path)
                .textSelection(.enabled)
            ScrollView {
                Text(skill.content)
                    .font(MarvinFont.code)
                    .textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(MarvinSpace.l)
            }
            .background(MarvinTheme.elevated, in: RoundedRectangle(cornerRadius: MarvinTheme.Radius.card))
            MarvinSheetFooter(leading: {
                Button {
                    let pb = NSPasteboard.general
                    pb.clearContents()
                    pb.setString(skill.path, forType: .string)
                } label: {
                    Label("Copy Path", systemImage: "doc.on.doc")
                }
            }, actions: {
                // Escape and Return both close: nothing here can be lost.
                Button("Done") { viewedSkill = nil }
                    .keyboardShortcut(.cancelAction)
                    .buttonStyle(.borderedProminent)
            })
        }
        .padding(MarvinSpace.sheet)
        .frame(minWidth: 560, idealWidth: 720, minHeight: 440, idealHeight: 560)
    }

    // MARK: - What the library shows

    private static let words = PaneLibraryWords(
        title: "Skills", symbol: "sparkles.rectangle.stack", one: "skill", browse: "Suggested",
        addHelp: "Add skills from a Git repository or a marketplace",
        about: "A skill is a set of instructions for one kind of task. MARVIN reads it when a task calls for it.",
        offered: "suggested for this project",
        browseAbout: [
            "Some fit the languages and tools found in this project. Others are ideas MARVIN had after reading its code.",
            "Nothing here is installed or built until you choose it. Each one says what its button does.",
        ],
        nothingYet: "Add one from GitHub, or look under Suggested for ones that fit this project.",
        browseEmpty: ("Nothing suggested", "MARVIN found no skill that fits this project."),
        nothingToCheck: "No installed skill has a source. Compare them with a repository (in the menu above), or choose Set Source… in a skill's details. Skills you wrote need none.",
        groupHelp: [
            "attention": "Installed, but not working as it should.",
            "enabled": "The skills MARVIN is told to use here. It picks them from the project's own files until you switch one yourself.",
            "available": "Installed in ~/.claude/skills, but not among the ones MARVIN is told to use in this project.",
        ])

    private var model: PaneLibraryModel {
        var m = PaneLibraryModel(phase: .ready)
        m.notice = notice ?? desk.notice
        m.onDismissNotice = { withAnimation { notice = nil; desk.notice = nil } }
        m.onRefresh = { Task { await refresh() } }
        m.onAdd = { openAddSheet() }
        guard bridge.projectWorkDir != nil else { m.phase = .noProject; return m }
        // Another project's skills are not "from before", they are wrong.
        guard let index, sync.shows(bridge.projectWorkDir) else {
            m.phase = loadError != nil ? .failed : .loading("Reading the installed skills…")
            return m
        }
        m.items = index.userGlobal.map { item($0) } + index.projectLocal.map { item($0) }
            + index.suggestions.map { item($0) } + (index.discovered?.suggestions ?? []).map { item($0) }
            + [reviewItem(index.audit)]
        m.offers = [
            LibraryGroup(key: "suggested", title: "Fits this project"),
            LibraryGroup(key: "ideas", title: "Ideas from MARVIN", keepWhenEmpty: true),
            LibraryGroup(key: "review", title: "Skill review"),
        ]
        m.extras = [
            "suggested": PaneLibraryGroupExtra(note: "Matched to \(index.fingerprint.tags.joined(separator: ", "))."),
            "ideas": ideasExtra(index.discovered),
        ]
        m.offered = index.suggestions.filter { !$0.alreadyInstalled }.count + (index.discovered?.suggestions.count ?? 0)
        m.extras.merge(desk.extras(project: shownProject)) { own, _ in own }
        m.checkable = desk.model.state.checkable("skill")
        m.checkedAt = desk.model.checkedAt
        m.checking = desk.model.checking || desk.model.state.checking
        m.looks = desk.model.state.look
        m.bulk = desk.model.bulk
        m.isStale = loadError != nil
        m.onCheck = { desk.check(project: shownProject) }
        m.onUpdateAll = { ids in updateAll(ids) }
        m.onReview = { ids in review(ids) }
        if desk.model.state.rows(of: "skill").contains(where: { $0.state == .yours }) {
            m.onCompare = { desk.sheet = .compare(project: shownProject) }
        }
        return m
    }

    private func ideasExtra(_ block: SkillsIndexResponse.DiscoveredBlock?) -> PaneLibraryGroupExtra {
        let some = !(block?.suggestions.isEmpty ?? true)
        var note = "MARVIN can read this codebase and propose skills for it. That is one model call, about 1 to 3¢."
        if let at = block?.discoveredAt {
            note = some ? "From this codebase as it was on \(FriendlyDate.day(at))" : "MARVIN found nothing to propose on \(FriendlyDate.day(at))"
            note += block?.costCents.map { " (\($0)¢)." } ?? "."
            if block?.stale == true { note += " The project has changed since." }
        }
        return PaneLibraryGroupExtra(
            note: note, actionTitle: some ? "Discover Again" : "Discover",
            actionHelp: "Ask MARVIN which skills would help in this codebase. One model call, about 1 to 3¢; the answer is kept in .marvin/discovered-skills.json.",
            busyLabel: discovering.contains(shownProject ?? "") ? "Discovering skills" : nil,
            action: { Task { await runDiscovery() } })
    }

    // MARK: Installed

    private func item(_ s: SkillsIndexResponse.InstalledSkill) -> PaneLibraryItem {
        let on = sync.isOn(s.name, in: sync.readFor)
        let issue = s.loadIssue.map { LibraryIssue(blocked: $0.blocked, reason: $0.reason) }
        var item = installed(name: s.name, description: s.description, path: s.path, scope: "user-global", source: s.source, issue: issue, on: on)
        item.kind = "Installed for all projects"
        item.switchNote = on ? "MARVIN is told to use it here when a task calls for it." : "Installed, but not among the skills MARVIN is told to use here."
        item.onToggle = { on in Task { await toggleSkill(s.name, on: on) } }
        if issue != nil { item.remedy = Self.remedy }
        return item
    }

    /// A skill kept in the project is always on there; it has no switch.
    private func item(_ s: SkillsIndexResponse.ProjectLocalSkill) -> PaneLibraryItem {
        let issue = s.loadIssue.map { LibraryIssue(blocked: $0.blocked, reason: $0.reason) }
        var item = installed(name: s.name, description: s.description, path: s.path, scope: "project-local", source: s.source, issue: issue, on: true)
        item.kind = "Belongs to this project"
        if issue?.blocked != true {
            item.tag = "Always on"
            item.tagHelp = "It belongs to this project, so it has no switch"
        }
        item.switchNote = "A skill that belongs to a project has no switch. To turn it off, move its folder out of .marvin/skills."
        if issue != nil { item.remedy = Self.remedy }
        return item
    }

    private static let remedy = "Correct the top of its SKILL.md, then choose Refresh."

    private func installed(name: String, description: String, path: String, scope: String, source: SkillSourceInfo?,
                           issue: LibraryIssue?, on: Bool) -> PaneLibraryItem {
        let folder = ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent
        let row = desk.model.row(LibraryRow.skillID(folder: folder, inProject: scope == "project-local"))
        let text = SkillRowDescription.display(description)
        let entry = LibraryEntry(id: path, name: name, summary: text.isPlaceholder ? "" : text.text,
                                 place: .installed(on: on), issue: issue, update: row.map(desk.model.update(of:)) ?? .none,
                                 proposed: row?.proposalSentence != nil)
        var item = PaneLibraryItem(entry: entry)
        if text.isPlaceholder, issue == nil { item.notes = ["MARVIN chooses a skill by its description, so it will hardly pick this one."] }

        item.actions.append(PaneRowItem(id: "view", title: "View SKILL.md", systemImage: "doc.text", perform: { openSkillFile(path) }))
        item.actions.append(PaneRowItem(id: "reveal", title: "Show in Finder", systemImage: "folder", perform: {
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
        }))
        if issue != nil {
            item.actions.append(PaneRowItem(id: "refresh", title: "Refresh", systemImage: "arrow.clockwise", perform: { Task { await refresh() } }))
        }
        item.actions.append(copy("Copy Name", name))
        if let url = source?.url { item.actions.append(copy("Copy Source URL", url)) }

        if let source {
            item.facts.append(PaneLibraryFact(label: "Added", value: FriendlyDate.day(source.installedAt)))
            item.facts.append(PaneLibraryFact(label: "Last fetched", value: FriendlyDate.day(source.lastUpdated)))
        }
        item.facts.append(PaneLibraryFact(label: "Folder", value: ((path as NSString).deletingLastPathComponent as NSString).abbreviatingWithTildeInPath, mono: true))
        item.facts.append(PaneLibraryFact(label: "To remove it", value: "Delete the folder, then choose Refresh."))
        desk.dress(&item, row: row, fetched: source?.lastUpdated, project: shownProject,
                   folder: URL(fileURLWithPath: (path as NSString).deletingLastPathComponent, isDirectory: true)) { await refresh() }
        return item
    }

    private func copy(_ title: String, _ text: String) -> PaneRowItem {
        PaneRowItem(id: title, title: title, systemImage: "doc.on.doc", menuOnly: true, perform: {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        })
    }

    // MARK: Suggested

    /// From the project's fingerprint. MARVIN installs and builds nothing here
    /// (ADR-0025): the button copies a prompt, and says so.
    private func item(_ s: SkillsIndexResponse.Suggestion) -> PaneLibraryItem {
        let install = s.verb == "install"
        var item = PaneLibraryItem(entry: LibraryEntry(
            id: "suggestion:\(s.id)", name: s.name, summary: s.rationale, keywords: s.matchedTags, place: .offered(group: "suggested")))
        if s.alreadyInstalled {
            item.tag = "Installed"
            item.kind = "Installed already"
        } else {
            item.rowVerb = "Copy Prompt"
            item.kind = install ? "Would be added for all projects" : "Would be built for this project only"
            item.actionNote = "The button copies a prompt. Paste it into the chat, read it and send it; nothing is \(install ? "installed" : "built") before that."
            item.actions = [PaneRowItem(id: "go", title: install ? "Copy Install Prompt" : "Copy Build Prompt", systemImage: "doc.on.clipboard",
                                        role: .primary, enabled: inFlightAction == nil, perform: { Task { await dispatchInstallOrBuild(s) } })]
        }
#if MARVIN_RUST
        // An install would go into ~/.claude; a build writes to the project.
        if install { item.actions = []; item.rowVerb = nil; item.actionNote = nil }
#endif
        if !s.matchedTags.isEmpty { item.facts = [PaneLibraryFact(label: "Matched", value: s.matchedTags.joined(separator: ", "))] }
        return item
    }

    /// Proposed by the model for this codebase (ADR-0028).
    private func item(_ s: SkillsIndexResponse.DiscoveredSuggestion) -> PaneLibraryItem {
        var item = PaneLibraryItem(entry: LibraryEntry(
            id: "discovered:\(s.id)", name: s.name, summary: s.description, keywords: [s.rationale], place: .offered(group: "ideas")))
        item.kind = "Would be built for this project only"
        item.rowVerb = "Build"
        item.notes = [s.rationale]
        item.busy = buildingSuggestion == s.name
        item.actions = [
            PaneRowItem(id: "build", title: "Build Skill", systemImage: "hammer", role: .primary, enabled: buildingSuggestion == nil,
                        help: "Write the proposed SKILL.md to .marvin/skills/\(s.name)", perform: { Task { await buildDiscovered(s) } }),
            PaneRowItem(id: "review", title: "Read the Proposal…", systemImage: "doc.text.magnifyingglass", perform: { inspectedDiscovered = s }),
        ]
        return item
    }

    /// Whether somebody has looked over what this project uses (`.marvin/skills.md`).
    private func reviewItem(_ audit: SkillsIndexResponse.AuditBlock) -> PaneLibraryItem {
        var item = PaneLibraryItem(entry: LibraryEntry(
            id: "review", name: audit.decided ? "Reviewed" : "Not reviewed yet",
            summary: audit.decisionLine ?? (audit.decided ? "The reminder is off." : "MARVIN is reminded of this in every new session."),
            keywords: ["audit"], place: .offered(group: "review")))
        item.nameIsIdentifier = false
        item.kind = "Which skills this project uses"
        item.busy = inFlightAction == "park" || inFlightAction == "unpark"
        item.actionNote = "Marking the skills as reviewed writes .marvin/skills.md and stops the reminder. It installs, removes and switches nothing."
        item.actions = [audit.decided
            ? PaneRowItem(id: "unpark", title: "Remind Me Again", systemImage: "bell", role: .primary, enabled: inFlightAction == nil,
                          help: "Delete .marvin/skills.md, so MARVIN asks again.", perform: { Task { await unpark() } })
            : PaneRowItem(id: "park", title: "Mark as Reviewed", systemImage: "checkmark.seal", role: .primary, enabled: inFlightAction == nil,
                          perform: { Task { await parkAll() } })]
        return item
    }

    /// Show what was just added.
    private func reveal(_ name: String?) {
        guard let name, let index else { return }
        let path = index.projectLocal.first { $0.name == name && addScope == "project-local" }?.path
            ?? index.userGlobal.first { $0.name == name }?.path
        if let path { place.reveal(path, in: .installed) }
    }

    private func openAddSheet() {
        addError = nil; addCandidates = []; addSelected = []
        addPlugins = []; addMarketplace = nil
        addSheetOpen = true
    }

    // MARK: Notices

    /// Something worked; it leaves on its own.
    @MainActor private func flash(_ text: String) { show(PaneNotice(kind: .success, text: text)) }

    /// Something failed; it stays until dismissed (ADR-0114).
    @MainActor private func fail(_ headline: String, _ detail: String) {
        show(PaneNotice(kind: .error, headline: headline, detail: detail))
    }

    @MainActor private func show(_ n: PaneNotice) {
        MarvinMotion.with { notice = n }
        guard case .auto(let seconds) = n.dismissal else { return }
        Task { @MainActor in
            try? await Task.sleep(for: .seconds(seconds))
            withAnimation { if notice == n { notice = nil } }
        }
    }

    /// The open project, when the list on screen is its own. Every action takes it
    /// once, at the start: what follows can outlast the project being open.
    private var shownProject: String? { sync.shows(bridge.projectWorkDir) ? bridge.projectWorkDir : nil }

    /// " in atlas" when `project` is no longer the open one.
    private func elsewhere(_ project: String?) -> String { LibrarySync.elsewhere(project, open: bridge.projectWorkDir) }

    private func sayListIsOld() {
        show(PaneNotice(kind: .info, text: "Another project was opened. Nothing was changed; try again when its skills are listed."))
    }

    private func rows(_ ids: [String]) -> [LibraryRow] {
        ids.compactMap { path in
            let folder = ((path as NSString).deletingLastPathComponent as NSString).lastPathComponent
            let inProject = index?.projectLocal.contains { $0.path == path } == true
            return desk.model.row(LibraryRow.skillID(folder: folder, inProject: inProject))
        }
    }

    /// Update the rows of these entries. The run stays with the project it began
    /// in, also when another one is opened meanwhile.
    private func updateAll(_ ids: [String]) {
        guard let project = shownProject else { return sayListIsOld() }
        desk.updateAll(rows(ids), project: project) { await refresh() }
    }

    private func review(_ ids: [String]) {
        guard let project = shownProject else { return sayListIsOld() }
        desk.sheet = .review(rows(ids).map(\.id), project: project)
    }

    /// Switch a user-global skill on or off in the project (ADR-0037). The first
    /// one writes an explicit choice to `.marvin/skills.json`.
    private func toggleSkill(_ name: String, on: Bool) async {
        let open = bridge.projectWorkDir
        guard sync.turn(name, on: on, open: open), let open else { return sayListIsOld() }
        var wrote = false
        while let write = sync.nextWrite(in: open) {
            let saved = await save(write)
            sync.finishWrite(write, saved: saved)
            wrote = true
        }
        if wrote { await refresh() }
    }

    private func save(_ write: LibrarySync.Write) async -> Bool {
        var req = URLRequest(url: ServerConfig.baseURL.appendingPathComponent("api/skills/enable"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        req.httpBody = try? JSONSerialization.data(
            withJSONObject: ["workDir": write.project, "enabled": write.enabled]
        )
        return await send(req, orSay: "Could not switch \(write.name)", in: write.project)
    }

    /// A write whose answer is only "it worked". A refusal used to look like a
    /// switch that would not move.
    @discardableResult
    private func send(_ req: URLRequest, orSay headline: String, in project: String) async -> Bool {
        do {
            let (data, resp) = try await UserKey.send(req)
            guard let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) else { return true }
            fail(headline + elsewhere(project), (try? JSONDecoder().decode([String: String].self, from: data))?["error"] ?? "HTTP \(http.statusCode)")
        } catch {
            fail(headline + elsewhere(project), ErrorText.plain(error))
        }
        return false
    }

    // MARK: - Networking

    private var apiBase: URL { ServerConfig.baseURL }

    private func refresh() async {
        guard let workDir = bridge.projectWorkDir else { return }
        let read = sync.startRead(of: workDir)
        // Retry after a failed first load shows that it is trying.
        if !sync.shows(workDir) { loadError = nil }
        var comps = URLComponents(url: apiBase.appendingPathComponent("api/skills"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "workDir", value: workDir)]
        guard let url = comps.url else { return }
        var req = URLRequest(url: url)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        do {
            let (data, _) = try await UserKey.send(req)
            let parsed = try JSONDecoder().decode(SkillsIndexResponse.self, from: data)
            // Only user-global skills have a switch; project-local ones are always
            // active and never sent.
            let switchable = Set(parsed.userGlobal.map(\.name))
            let enabled = switchable.intersection(parsed.enablement?.active ?? [])
            guard sync.finishRead(read, enabled: enabled, open: bridge.projectWorkDir) else { return }
            index = parsed
            loadError = nil
            await desk.model.load(project: workDir)
        } catch {
            // The project changed under the request; the new one reads for itself.
            guard !Task.isCancelled, sync.isCurrent(read, open: bridge.projectWorkDir) else { return }
            loadError = "Couldn't load the skills. \(ErrorText.plain(error))"
        }
    }

    private func parkAll() async {
        guard let workDir = shownProject else { return sayListIsOld() }
        await MainActor.run { self.inFlightAction = "park" }
        defer { Task { @MainActor in self.inFlightAction = nil } }

        var req = URLRequest(url: apiBase.appendingPathComponent("api/skills/park"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        let body: [String: Any] = [
            "workDir": workDir,
            "note": "parked from Skills pane",
        ]
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        await send(req, orSay: "Could not mark the skills as reviewed", in: workDir)
        await refresh()
    }

    private func unpark() async {
        guard let workDir = shownProject else { return sayListIsOld() }
        await MainActor.run { self.inFlightAction = "unpark" }
        defer { Task { @MainActor in self.inFlightAction = nil } }

        var comps = URLComponents(url: apiBase.appendingPathComponent("api/skills/park"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "workDir", value: workDir)]
        guard let url = comps.url else { return }
        var req = URLRequest(url: url)
        req.httpMethod = "DELETE"
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        await send(req, orSay: "Could not turn the reminder on", in: workDir)
        await refresh()
    }

    private func dispatchInstallOrBuild(_ s: SkillsIndexResponse.Suggestion) async {
        await MainActor.run { self.inFlightAction = s.id }
        defer { Task { @MainActor in self.inFlightAction = nil } }

        // We don't auto-install or auto-build (ADR-0025 trust contract).
        // We copy a draft prompt to the clipboard; the user reviews and
        // pastes it into the chat composer. Going through the clipboard
        // avoids threading a new "prefill composer" IPC channel through
        // ChatService — the chat input is local state in ChatInputView.
        let prompt: String
        if s.verb == "install" {
            prompt = """
            Please walk me through installing the `\(s.name)` skill from \
            the Anthropic skills repo into `~/.claude/skills/`. Reason: \
            \(s.rationale)
            """
        } else {
            prompt = """
            Please use the `skill-creator` skill to build a new \
            project-local skill at `<workDir>/.marvin/skills/\(s.name)/SKILL.md`. \
            Seed it with the fingerprint tags: \(s.matchedTags.joined(separator: ", ")). \
            Reason: \(s.rationale)
            """
        }
        await MainActor.run {
            let pb = NSPasteboard.general
            pb.clearContents()
            pb.setString(prompt, forType: .string)
            self.flash("Prompt copied — paste into chat to review and run.")
        }
    }

    private func openSkillFile(_ path: String) {
        // Skills live OUTSIDE the project workDir (`~/.claude/skills/...`)
        // so the sandboxed /api/files/raw endpoint refuses them. We hit
        // /api/skills/content instead, which applies a tight whitelist
        // (~/.claude/skills/ + <workDir>/.marvin/skills/) and returns the
        // file content directly. Result renders in the .sheet defined on
        // the root body via `viewedSkill`.
        Task {
            var components = URLComponents(
                url: ServerConfig.baseURL.appendingPathComponent("api/skills/content"),
                resolvingAgainstBaseURL: false
            )!
            var items: [URLQueryItem] = [URLQueryItem(name: "path", value: path)]
            if let workDir = await MainActor.run(body: { bridge.projectWorkDir }) {
                items.append(URLQueryItem(name: "workDir", value: workDir))
            }
            components.queryItems = items
            guard let url = components.url else { return }
            var req = URLRequest(url: url)
            req.cachePolicy = .reloadIgnoringLocalCacheData
            do {
                let (data, response) = try await UserKey.send(req)
                if let http = response as? HTTPURLResponse, http.statusCode >= 400 {
                    let errBody = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
                        ?? "HTTP \(http.statusCode)"
                    await MainActor.run {
                        self.fail("Could not open the skill", errBody)
                    }
                    return
                }
                struct Payload: Decodable { let path: String; let content: String }
                let parsed = try JSONDecoder().decode(Payload.self, from: data)
                let name = URL(fileURLWithPath: parsed.path)
                    .deletingLastPathComponent().lastPathComponent
                await MainActor.run {
                    self.viewedSkill = ViewedSkill(
                        name: name,
                        path: parsed.path,
                        content: parsed.content
                    )
                }
            } catch {
                await MainActor.run {
                    self.fail("Could not open the skill", ErrorText.plain(error))
                }
            }
        }
    }
}
