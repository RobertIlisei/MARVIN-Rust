// PluginsPane — the Plugins screen of the left area (ADR-0053).
//
// The layout is `PaneLibrary`, shared with Skills. This file supplies its data
// and words, the install sheet, and the calls:
//
//   Installed   ~/.claude/plugins, the registry Claude Code's `/plugin` writes too;
//               a switch per project (`.marvin/plugins.json`)
//   Updates     what `/api/plugins/update` said, for plugins MARVIN installed
//   Browse      the catalogs of the known marketplaces
//
// A plugin brings skills, slash commands, MCP servers (each call asks first) and
// agents (read-only, ADR-0054). Its hooks are never loaded. All data comes from
// `GET /api/plugins?workDir=…`, read again when the project changes, on Refresh
// and after a write.

import AppKit
import MARVINLogic
import SwiftUI

// MARK: - Wire types (decoded from /api/plugins)

private struct PluginsResponse: Decodable {
    let plugins: [PluginSummary]
    /// Browseable marketplace catalog (absent on the POST-toggle echo).
    let catalog: [CatalogPlugin]?
}

private struct CatalogPlugin: Decodable, Identifiable {
    let marketplace: String
    let name: String
    let displayName: String?
    let description: String?
    let category: String?
    let author: String?
    let installed: Bool
    var id: String { "\(marketplace)/\(name)" }
    var title: String { displayName ?? name }
    var isAnthropic: Bool { (author ?? "").caseInsensitiveCompare("Anthropic") == .orderedSame }
}

private struct PluginSummary: Decodable, Identifiable {
    let key: String
    let name: String
    let marketplace: String?
    let author: String?
    let version: String?
    let description: String?
    let skills: [String]
    let commands: [String]
    let agents: [String]
    let hasMcp: Bool
    let hasHooks: Bool
    let enabled: Bool
    /// Where MARVIN installed this from (ADR-0071). Absent for plugins that
    /// arrived through the Claude Code /plugin UI — not ours to update.
    let source: SourceInfo?
    var id: String { key }
}

/// Recorded install provenance (ADR-0071).
private struct SourceInfo: Decodable {
    let url: String?
    let marketplace: String?
    let plugin: String?
    let installedAt: String
    let lastUpdated: String
    /// False when the record exists but can't be re-fetched from.
    let updatable: Bool
}

/// One row's result from POST /api/plugins/update.
private struct UpdateOutcome: Decodable, Identifiable {
    let key: String
    let name: String
    /// "updated" | "up-to-date" | "update-available" | "error"
    let status: String
    let error: String?
    let fromVersion: String?
    let toVersion: String?
    var id: String { key }
}

private extension LibraryUpdate {
    static func from(_ o: UpdateOutcome) -> LibraryUpdate {
        from(status: o.status, error: o.error, fromVersion: o.fromVersion, toVersion: o.toVersion)
    }
}

private struct UpdateResponse: Decodable {
    let ok: Bool?
    let error: String?
    let results: [UpdateOutcome]?
}

// MARK: - View

@MainActor struct PluginsPane: View {
    @Environment(MarvinBridge.self) private var bridge

    @State private var plugins: [PluginSummary] = []
    @State private var catalog: [CatalogPlugin] = []
    /// Which project the list was read for, and the switches still being saved.
    @State private var sync = LibrarySync()
    @State private var loadError: String?
    /// The outcome of the last action, with its kind (ADR-0114). "Installed
    /// marvin-graph" and "Install failed: HTTP 500" used to be the same
    /// pixels behind the same puzzle-piece icon, both gone in three seconds.
    @State private var notice: PaneNotice?
    /// The tab, the filter, the selected row and whether its detail is open.
    @State private var place: LibraryPlace
    @State private var groups = PaneCollapseStore(pane: "plugins")
    /// "Update all" is at entry `done` of `total`.
    @State private var bulk: (done: Int, total: Int)?
    /// The one catalog entry currently installing.
    @State private var installingFromCatalog: String?

    // Update state (ADR-0071): last check result per plugin key, plus which
    // key is mid-update so its button can spin.
    @State private var updates: [String: LibraryUpdate] = [:]
    @State private var updatingKey: String?
    @State private var checkingUpdates = false
    @State private var checkedAt: Date?

    // Install sheet state.
    @State private var installSheetOpen = false
    @State private var installURL = ""
    @State private var installBusy = false
    @State private var installError: String?
    @State private var marketplacePlugins: [InstallCandidate] = []
    @State private var marketplaceName: String?

    /// The snapshot harness shows the pane after an update check ran and at a
    /// place in it (`SurfaceSnapshotPaneKit`); nothing else passes arguments.
    init(seedUpdates: [String: LibraryUpdate] = [:], seedCheckedAt: Date? = nil, seedPlace: LibraryPlace = LibraryPlace()) {
        _updates = State(initialValue: seedUpdates)
        _checkedAt = State(initialValue: seedCheckedAt)
        _place = State(initialValue: seedPlace)
    }

    struct InstallCandidate: Decodable, Identifiable {
        let name: String
        let displayName: String?
        let description: String?
        var id: String { name }
        var title: String { displayName ?? name }
    }

    var body: some View {
        PaneLibrary(words: Self.words, model: model, place: $place, groups: groups)
        .task(id: bridge.projectWorkDir) {
            await refresh()
        }
        .sheet(isPresented: $installSheetOpen) { installSheet }
        // A pane absorbs compression and clips; it never negotiates for
        // width. All seven stay mounted in one ZStack, so the widest
        // intrinsic minimum among them becomes the sidebar's, and the
        // overflow pushes the 44pt rail off the left edge (ADR-0114).
        // Nor for height, or the column is pushed up under the title bar.
        .frame(minWidth: 0, maxWidth: .infinity, minHeight: 0, maxHeight: .infinity, alignment: .topLeading)
        .clipped()
    }

    // MARK: - What the library shows

    private static let words = PaneLibraryWords(
        title: "Plugins", symbol: "puzzlepiece.extension", one: "plugin", browse: "Browse",
        addHelp: "Add a plugin from a Git repository or a marketplace",
        about: "A plugin brings several things at once: skills, slash commands, agents and MCP servers.",
        offered: "more to browse",
        browseAbout: ["Installing copies a plugin into ~/.claude/plugins and runs nothing. It is off in every project until you switch it on there."],
        nothingYet: "Look under Browse, or add one from a repository. Plugins installed with Claude Code's /plugin command show up here too.",
        browseEmpty: ("Nothing to browse", "Every plugin of your marketplaces is installed, or no marketplace is set up. Claude Code adds one with /plugin marketplace add."),
        nothingToCheck: "MARVIN can only update plugins it installed itself. The ones here came through Claude Code's /plugin command, which updates them.",
        groupHelp: [
            "attention": "Installed, but not working as it should.",
            "enabled": "Loaded into this project: skills, slash commands, MCP servers (each call asks first) and read-only agents.",
            "available": "Installed in ~/.claude/plugins, so Claude Code sees them too, but not loaded in this project.",
        ])

    private var model: PaneLibraryModel {
        var m = PaneLibraryModel(phase: .ready)
        m.notice = notice
        m.onDismissNotice = { withAnimation { notice = nil } }
        m.onRefresh = { Task { await refresh() } }
        m.onAdd = { openInstallSheet() }
        guard bridge.projectWorkDir != nil else { m.phase = .noProject; return m }
        // Another project's switches are not "from before", they are wrong.
        guard sync.shows(bridge.projectWorkDir) else {
            m.phase = loadError != nil ? .failed : .loading("Reading the installed plugins…")
            return m
        }
        let offered = catalog.filter { !$0.installed }
        m.items = plugins.map { item($0) } + offered.map { item($0) }
        m.offers = Set(offered.map(\.marketplace)).sorted().map { LibraryGroup(key: "marketplace:\($0)", title: $0) }
        m.offered = offered.count
        m.checkable = updatableCount
        m.checkedAt = checkedAt
        m.checking = checkingUpdates
        m.bulk = bulk
        m.isStale = loadError != nil
        m.onCheck = { Task { await checkAllUpdates() } }
        m.onUpdateAll = { ids in Task { await updateAll(ids) } }
        return m
    }

    /// How many installed plugins have a source to look at.
    private var updatableCount: Int { plugins.filter { $0.source?.updatable == true }.count }

    // MARK: Installed

    private func item(_ p: PluginSummary) -> PaneLibraryItem {
        let on = sync.isOn(p.name, in: sync.readFor)
        let update = updates[p.key] ?? .none
        let updatable = p.source?.updatable == true
        let summary = (p.description ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let entry = LibraryEntry(id: p.key, name: p.name, summary: summary, publisher: p.author ?? "",
                                 keywords: [p.marketplace ?? ""], place: .installed(on: on), update: update)
        var item = PaneLibraryItem(entry: entry)
        item.isAnthropic = Self.isAnthropic(p.author)
        let version = p.version.flatMap { $0.isEmpty || $0 == "unknown" ? nil : $0 }
        item.kind = Self.kind(author: p.author, p.marketplace, version.map { "version \($0)" })
        item.updateLine = update.line(fetched: p.source?.lastUpdated)
        item.updateSentence = update.sentence(fetched: p.source?.lastUpdated)
        item.busy = updatingKey == p.key
        item.onToggle = { on in Task { await toggle(p.name, on: on) } }
        item.switchNote = on ? "MARVIN loads it in this project." : "Installed, but not loaded in this project."
        if entry.failure != nil { item.remedy = "Check that its source is still there, then try again." }

        let idle = updatingKey == nil && !checkingUpdates && bulk == nil
        let refetch = { (title: String, main: Bool) in
            PaneRowItem(id: "update", title: title, systemImage: "arrow.triangle.2.circlepath", role: main ? .primary : .normal, enabled: idle,
                        help: "Fetch the newest version from \(p.source?.url ?? p.source?.marketplace ?? "its recorded source").", menuOnly: !main,
                        perform: { Task { await updateOne(p) } })
        }
        if entry.isWaiting { item.actions.append(refetch("Update", true)) }
        if entry.failure != nil { item.actions.append(refetch("Try Again", true)) }
        // `/api/plugins` sends no install path, so this opens the folder every
        // plugin lives in rather than inventing a field.
        item.actions.append(PaneRowItem(id: "reveal", title: "Show Plugins Folder", systemImage: "folder", perform: {
            let root = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent(".claude/plugins")
            NSWorkspace.shared.activateFileViewerSelecting([root])
        }))
        if !updatable {
            item.actions.append(PaneRowItem(
                id: "source", title: "Set Source…", systemImage: "link",
                help: "MARVIN did not install this one, so it knows no address to fetch updates from. Installing it through MARVIN once records it.",
                perform: { openInstallSheet(url: p.source?.url ?? "") }))
        }
        if updatable, !entry.isWaiting, entry.failure == nil { item.actions.append(refetch("Fetch Again", false)) }
        item.actions.append(copy("Copy Name", p.name))
        if let url = p.source?.url, !url.isEmpty { item.actions.append(copy("Copy Source URL", url)) }

        item.loads = Self.loads(p)
        item.facts = [PaneLibraryFact(label: "Source", value: p.source.map { $0.url.map(PaneLibraryFact.address) ?? $0.marketplace ?? "Recorded, without an address" }
                                      ?? "Installed through Claude Code, which updates it", mono: p.source?.url != nil)]
        if let version { item.facts.append(PaneLibraryFact(label: "Version", value: version)) }
        if let source = p.source {
            item.facts.append(PaneLibraryFact(label: "Added", value: FriendlyDate.day(source.installedAt)))
            item.facts.append(PaneLibraryFact(label: "Last fetched", value: FriendlyDate.day(source.lastUpdated)))
        }
        // Deliberately not an uninstall. The registry, installed_plugins.json, is
        // Claude Code's and both tools read it; removing an entry there is a
        // destructive edit across tools.
        item.facts.append(PaneLibraryFact(label: "To remove it", value: "Use /plugin in Claude Code. Both apps read the list it keeps."))
        return item
    }

    /// What a plugin brings, by name, and the one part MARVIN refuses (ADR-0054).
    private static func loads(_ p: PluginSummary) -> [PaneLibraryFact] {
        var out: [PaneLibraryFact] = []
        func add(_ label: String, _ names: [String], _ after: String = "") {
            if !names.isEmpty { out.append(PaneLibraryFact(label: label, value: names.joined(separator: ", ") + after)) }
        }
        add("Skills", p.skills)
        add("Commands", p.commands.map { $0.hasPrefix("/") ? $0 : "/\($0)" })
        add("Agents", p.agents, " (read-only: they look and report)")
        if p.hasMcp { out.append(PaneLibraryFact(label: "MCP servers", value: "Yes. Each call asks you first.")) }
        if out.isEmpty { out.append(PaneLibraryFact(label: "Nothing", value: "It has no part that MARVIN loads.")) }
        if p.hasHooks { out.append(PaneLibraryFact(label: "Hooks", value: "Not loaded. MARVIN never runs a plugin's hooks.", caution: true)) }
        return out
    }

    private static func isAnthropic(_ author: String?) -> Bool {
        (author ?? "").caseInsensitiveCompare("Anthropic") == .orderedSame
    }

    /// "Example Org · example-marketplace · version 1.4.0". Anthropic has its mark instead.
    private static func kind(author: String?, _ rest: String?...) -> String {
        ([isAnthropic(author) ? nil : author] + rest).compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    private func copy(_ title: String, _ text: String) -> PaneRowItem {
        PaneRowItem(id: title, title: title, systemImage: "doc.on.doc", menuOnly: true, perform: {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(text, forType: .string)
        })
    }

    // MARK: Browse

    private func item(_ c: CatalogPlugin) -> PaneLibraryItem {
        let entry = LibraryEntry(
            id: "catalog:\(c.id)", name: c.title, summary: (c.description ?? "").trimmingCharacters(in: .whitespacesAndNewlines),
            publisher: c.author ?? "", keywords: [c.name, c.category ?? "", c.marketplace], place: .offered(group: "marketplace:\(c.marketplace)"))
        var item = PaneLibraryItem(entry: entry)
        item.isAnthropic = Self.isAnthropic(c.author)
        item.kind = Self.kind(author: c.author, c.marketplace, c.category)
        item.busy = installingFromCatalog == c.id
        item.rowVerb = "Install"
        item.actionNote = "Installing copies it into ~/.claude/plugins and runs nothing. It stays off until you switch it on in a project."
        item.actions = [
            PaneRowItem(id: "install", title: "Install", systemImage: "arrow.down.circle", role: .primary, enabled: installingFromCatalog == nil,
                        perform: { Task { await installFromCatalog(c) } }),
            copy("Copy Name", c.name),
        ]
        return item
    }

    private func openInstallSheet(url: String? = nil) {
        installError = nil; marketplacePlugins = []; marketplaceName = nil
        if let url { installURL = url }
        installSheetOpen = true
    }

    /// Show the plugin that was just installed, so it can be switched on.
    private func reveal(_ name: String) {
        if let p = plugins.first(where: { $0.name == name }) { place.reveal(p.key, in: .installed) }
    }

    // MARK: - Install sheet

    var installSheet: some View {
        VStack(alignment: .leading, spacing: MarvinSpace.l) {
            MarvinSheetHeader(
                title: "Add a plugin",
                message: "Paste a plugin or marketplace repository. MARVIN copies the plugin into ~/.claude/plugins and runs nothing from the repository. Add only sources you trust."
            )
            TextField("https://github.com/owner/marketplace-or-plugin", text: $installURL)
                .textFieldStyle(.roundedBorder)
                .accessibilityLabel("Repository URL")
                .onSubmit { Task { await install() } }

            if !marketplacePlugins.isEmpty {
                MarvinDivider()
                MarvinSectionLabel("Marketplace \(marketplaceName.map { "“\($0)”" } ?? ""): pick a plugin")
                ScrollView {
                    VStack(alignment: .leading, spacing: MarvinSpace.m) {
                        ForEach(marketplacePlugins) { c in
                            HStack(alignment: .top, spacing: MarvinSpace.m) {
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(c.title).font(MarvinFont.code)
                                    if let d = c.description, !d.isEmpty {
                                        Text(d).font(MarvinFont.detail).foregroundStyle(MarvinTheme.textMuted).lineLimit(2)
                                    }
                                }
                                Spacer()
                                Button("Install") { Task { await install(plugin: c.name) } }
                                    .controlSize(.small)
                                    .disabled(installBusy)
                            }
                        }
                    }
                }
                // fixed: a list in a sheet; the sheet sizes to it
                .frame(height: 220)
            }

            if let err = installError {
                Label(err, systemImage: "exclamationmark.triangle.fill")
                    .font(MarvinFont.label)
                    .foregroundStyle(MarvinTheme.danger)
                    .fixedSize(horizontal: false, vertical: true)
            }

            MarvinSheetFooter(leading: {
                if installBusy { ProgressView().controlSize(.small) }
            }, actions: {
                Button("Cancel", role: .cancel) { installSheetOpen = false }
                    .keyboardShortcut(.cancelAction)
                Button("Fetch") { Task { await install() } }
                    .buttonStyle(.borderedProminent)
                    .disabled(installBusy || installURL.trimmingCharacters(in: .whitespaces).isEmpty)
            })
        }
        .marvinSheet(width: 520)
    }

    // MARK: - Networking

    private var apiBase: URL { ServerConfig.baseURL }

    private func refresh() async {
        guard let workDir = bridge.projectWorkDir else { return }
        let read = sync.startRead(of: workDir)
        // Retry after a failed first load shows that it is trying.
        if !sync.shows(workDir) { loadError = nil }

        var comps = URLComponents(url: apiBase.appendingPathComponent("api/plugins"), resolvingAgainstBaseURL: false)!
        comps.queryItems = [URLQueryItem(name: "workDir", value: workDir)]
        guard let url = comps.url else { return }
        var req = URLRequest(url: url)
        req.cachePolicy = .reloadIgnoringLocalCacheData
        do {
            let (data, _) = try await URLSession.shared.data(for: req)
            let parsed = try JSONDecoder().decode(PluginsResponse.self, from: data)
            guard take(parsed, from: read) else { return }
            loadError = nil
        } catch {
            // The project changed under the request; the new one reads for itself.
            guard !Task.isCancelled, sync.isCurrent(read, open: bridge.projectWorkDir) else { return }
            loadError = "Couldn't load the plugins. \(ErrorText.plain(error))"
        }
    }

    /// Show an answer, unless it is another project's or older than what is shown.
    private func take(_ answer: PluginsResponse, from read: LibrarySync.Read) -> Bool {
        let enabled = Set(answer.plugins.filter(\.enabled).map(\.name))
        guard sync.finishRead(read, enabled: enabled, open: bridge.projectWorkDir) else { return false }
        plugins = answer.plugins
        if let cat = answer.catalog { catalog = cat }
        return true
    }

    /// One-click install of a catalog entry from a KNOWN marketplace — no URL
    /// involved; the sidecar resolves it from the local marketplace clone.
    private func installFromCatalog(_ c: CatalogPlugin) async {
        await MainActor.run { installingFromCatalog = c.id }
        defer { Task { @MainActor in installingFromCatalog = nil } }

        var req = URLRequest(url: apiBase.appendingPathComponent("api/plugins/install"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        req.timeoutInterval = 90
        req.httpBody = try? JSONSerialization.data(
            withJSONObject: ["marketplace": c.marketplace, "plugin": c.name]
        )
        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
            if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                let detail = (try? JSONDecoder().decode([String: String].self, from: data))?["error"]
                    ?? "HTTP \(http.statusCode)"
                await MainActor.run { fail("Could not install \(c.name)", detail) }
            } else {
                await MainActor.run { flash("Installed \(c.name). It is off until you switch it on.") }
                await refresh()
                await MainActor.run { reveal(c.name) }
            }
        } catch {
            await MainActor.run { fail("Could not install \(c.name)", ErrorText.plain(error)) }
        }
    }

    /// Something worked; it leaves on its own.
    @MainActor private func flash(_ text: String) {
        show(PaneNotice(kind: .success, text: text))
    }

    /// Something failed; it stays until dismissed. The sentence is ours, the
    /// machine's words go underneath (ADR-0114).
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

    /// Switch one plugin on or off in the project. The route takes the whole list
    /// of what is on, so the saves go one after another.
    private func toggle(_ name: String, on: Bool) async {
        let open = bridge.projectWorkDir
        guard sync.turn(name, on: on, open: open), let open else {
            return show(PaneNotice(kind: .info, text: "Another project was opened. Nothing was changed; try again when its plugins are listed."))
        }
        while let write = sync.nextWrite(in: open) {
            let read = sync.startRead(of: open)
            let answer = await save(write)
            sync.finishWrite(write, saved: answer.saved)
            if let list = answer.list { _ = take(list, from: read) }
        }
    }

    /// The route answers a save with the list as it is afterwards.
    private func save(_ write: LibrarySync.Write) async -> (saved: Bool, list: PluginsResponse?) {
        var req = URLRequest(url: apiBase.appendingPathComponent("api/plugins"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        req.httpBody = try? JSONSerialization.data(
            withJSONObject: ["workDir": write.project, "enabled": write.enabled]
        )
        let refused: String
        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
            let status = (resp as? HTTPURLResponse)?.statusCode ?? 0
            if (200..<300).contains(status) {
                let place = elsewhere(write.project)
                flash("\(write.name) is \(write.on ? "on" : "off")\(place.isEmpty ? " in this project" : place).")
                return (true, try? JSONDecoder().decode(PluginsResponse.self, from: data))
            }
            // A non-2xx that did not throw used to do nothing at all, so a
            // refused toggle looked exactly like a no-op (ADR-0114).
            refused = (try? JSONDecoder().decode([String: String].self, from: data))?["error"] ?? "HTTP \(status)"
        } catch {
            refused = ErrorText.plain(error)
        }
        fail("Could not change \(write.name)\(elsewhere(write.project))", refused)
        return (false, nil)
    }

    /// " in atlas" when `project` is no longer the open one.
    private func elsewhere(_ project: String) -> String { LibrarySync.elsewhere(project, open: bridge.projectWorkDir) }

    private func install(plugin: String? = nil) async {
        let url = installURL.trimmingCharacters(in: .whitespaces)
        guard !url.isEmpty else { return }
        await MainActor.run { installBusy = true; installError = nil }
        defer { Task { @MainActor in installBusy = false } }

        var body: [String: Any] = ["url": url]
        if let plugin { body["plugin"] = plugin }

        var req = URLRequest(url: apiBase.appendingPathComponent("api/plugins/install"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        req.timeoutInterval = 90
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)

        struct InstallResponse: Decodable {
            let installed: Installed?
            let marketplace: Marketplace?
            let error: String?
            struct Installed: Decodable { let name: String; let key: String }
            struct Marketplace: Decodable { let name: String; let plugins: [InstallCandidate] }
        }
        do {
            let (data, resp) = try await URLSession.shared.data(for: req)
            let decoded = try? JSONDecoder().decode(InstallResponse.self, from: data)
            if let http = resp as? HTTPURLResponse, !(200..<300).contains(http.statusCode) {
                await MainActor.run { installError = decoded?.error ?? "Install failed (HTTP \(http.statusCode))." }
                return
            }
            if let mkt = decoded?.marketplace, !mkt.plugins.isEmpty {
                await MainActor.run { marketplacePlugins = mkt.plugins; marketplaceName = mkt.name; installError = nil }
                return
            }
            if let installed = decoded?.installed {
                await MainActor.run {
                    flash("Installed \(installed.name). It is off until you switch it on.")
                    installSheetOpen = false
                    installURL = ""; marketplacePlugins = []; marketplaceName = nil
                }
                await refresh()
                await MainActor.run { reveal(installed.name) }
                return
            }
            await MainActor.run { installError = decoded?.error ?? "Nothing was installed." }
        } catch {
            await MainActor.run { installError = ErrorText.plain(error) }
        }
    }

    // MARK: - Updates (ADR-0071)

    /// POST /api/plugins/update. `checkOnly` reports without installing.
    private func postUpdate(body: [String: Any]) async -> UpdateResponse? {
        var req = URLRequest(url: apiBase.appendingPathComponent("api/plugins/update"))
        req.httpMethod = "POST"
        req.setValue("application/json", forHTTPHeaderField: "Content-Type")
        req.setValue("1", forHTTPHeaderField: "X-Marvin-Client")
        // A bulk check shallow-clones once per plugin — generous, but bounded.
        req.timeoutInterval = 180
        req.httpBody = try? JSONSerialization.data(withJSONObject: body)
        do {
            let (data, _) = try await URLSession.shared.data(for: req)
            return try? JSONDecoder().decode(UpdateResponse.self, from: data)
        } catch {
            await MainActor.run { fail("Update check failed", ErrorText.plain(error)) }
            return nil
        }
    }

    /// Check every plugin with a recorded source. Installs nothing; Update
    /// does that, so a check is always safe to run.
    private func checkAllUpdates() async {
        await MainActor.run { checkingUpdates = true }
        defer { Task { @MainActor in checkingUpdates = false } }

        guard let resp = await postUpdate(body: ["all": true, "checkOnly": true]) else { return }
        let results = resp.results ?? []
        await MainActor.run {
            for r in results { updates[r.key] = .from(r) }
            if !results.isEmpty { checkedAt = Date() }
            let available = results.filter { $0.status == "update-available" }.count
            let failed = results.filter { $0.status == "error" }.count
            // The tab says how many wait and what is up to date; only what went
            // wrong needs a notice as well.
            if available == 0, failed > 0 {
                show(PaneNotice(kind: .warning, headline: "\(failed) plugin\(failed == 1 ? "" : "s") could not be checked.",
                                detail: "Each says why, under Could not be updated."))
            }
        }
    }

    /// Update the given plugins one after another, and say once what happened.
    private func updateAll(_ ids: [String]) async {
        let targets = plugins.filter { ids.contains($0.key) }
        guard !targets.isEmpty, bulk == nil else { return }
        await MainActor.run { bulk = (0, targets.count) }
        defer { Task { @MainActor in bulk = nil; updatingKey = nil } }
        var run = LibraryUpdateRun(project: nil)
        for (i, p) in targets.enumerated() {
            await MainActor.run { bulk = (i, targets.count); updatingKey = p.key }
            let outcome = await postUpdate(body: ["key": p.key])?.results?.first
            await MainActor.run { updates[p.key] = outcome.map { .from($0) } ?? .failed("MARVIN's server did not answer.") }
            run.record(worked: outcome != nil && outcome?.status != "error")
        }
        let end = run.outcome(one: "plugin", open: bridge.projectWorkDir)
        show(PaneNotice(kind: run.failed == 0 ? .success : .warning, headline: end.headline, detail: end.detail))
        await refresh()
    }

    /// Fetch and install the latest for one plugin.
    private func updateOne(_ p: PluginSummary) async {
        await MainActor.run { updatingKey = p.key }
        defer { Task { @MainActor in updatingKey = nil } }

        guard let resp = await postUpdate(body: ["key": p.key]) else {
            await MainActor.run { updates[p.key] = .failed("MARVIN's server did not answer.") }
            return
        }
        guard let outcome = resp.results?.first else {
            let why = resp.error ?? "The update returned nothing."
            await MainActor.run { updates[p.key] = .failed(why); fail("Could not update \(p.name)", why) }
            return
        }
        await MainActor.run {
            updates[p.key] = .from(outcome)
            switch outcome.status {
            case "updated":
                let to = outcome.toVersion.map { " → v\($0)" } ?? ""
                flash("Updated \(outcome.name)\(to).")
            case "up-to-date":
                flash("\(outcome.name) is already up to date.")
            default:
                fail("Could not update \(outcome.name)", outcome.error ?? "unknown error")
            }
        }
        if outcome.status == "updated" { await refresh() }
    }
}
